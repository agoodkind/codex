//! Exercises real app-server side chats, including their policy, titles, and restored transcripts.

#![cfg(test)]

use super::*;
use crate::app::session_lifecycle::ThreadAttachPresentation;
use crate::app_event::AgentsOverviewAction;
use crate::app_server_session::AppServerSessionEvent;
use crate::app_server_session::SideChatStorage;
use crate::sidebar_chooser::side_chat_label;
use codex_app_server_client::AppServerEvent;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use serde_json::json;

/// Captures one real model request and waits until its turn can be inherited by a fork.
pub(super) async fn ask(
    server: &mut AppServerSession,
    model: &wiremock::MockServer,
    thread: ThreadId,
    text: &str,
) -> Result<responses::ResponsesRequest> {
    let mock = responses::mount_sse_once_match(
        model,
        wiremock::matchers::header("thread-id", thread.to_string()),
        responses::sse(vec![
            responses::ev_assistant_message("reply", "Answer"),
            responses::ev_completed("done"),
        ]),
    )
    .await;
    start_question(server, thread, text).await?;
    wait_for_answer(server, thread).await;
    Ok(mock.single_request())
}

async fn start_question(
    server: &mut AppServerSession,
    thread: ThreadId,
    text: &str,
) -> Result<Turn> {
    let request_id = server.next_request_id();
    let response: TurnStartResponse = server
        .request_handle()
        .request_typed(ClientRequest::TurnStart {
            request_id,
            params: TurnStartParams {
                thread_id: thread.to_string(),
                input: vec![UserInput::Text {
                    text: text.to_owned(),
                    text_elements: Vec::new(),
                }],
                ..Default::default()
            },
        })
        .await?;
    Ok(response.turn)
}

async fn wait_for_answer(server: &mut AppServerSession, thread: ThreadId) -> Turn {
    loop {
        let event = server.next_event().await.expect("connected app-server");
        if let AppServerEvent::ServerNotification(n) = event.event
            && let ServerNotification::TurnCompleted(completed) = *n
            && completed.thread_id == thread.to_string()
        {
            return completed.turn;
        }
    }
}

#[test]
fn ag_model_changes_only_the_selected_side_chat() -> Result<()> {
    super::session_lifecycle_requests::run_embedded_tui_scenario("side-chat-model", async || {
        for storage in [SideChatStorage::Attached, SideChatStorage::Temporary] {
            check_side_chat_model(storage).await?;
        }
        Ok(())
    })
}

async fn open_side_chat(
    app: &mut App,
    tui: &mut crate::tui::Tui,
    events: &mut UnboundedReceiver<AppEvent>,
    storage: SideChatStorage,
    model_uri: &str,
) -> Result<(AppServerSession, ThreadId, ThreadId)> {
    let config = app_test_support::MockResponsesConfig::new(model_uri)
        .with_root_config("tui.suggestions.automatic = false");
    match storage {
        SideChatStorage::Attached => config.enable_feature(Feature::TuiWorkspace),
        SideChatStorage::Temporary => config.disable_feature(Feature::TuiWorkspace),
    }
    .write(&app.config.codex_home)?;
    app.config = app
        .rebuild_config_for_cwd(app.config.cwd.to_path_buf())
        .await?;
    app.local_settings.transcript_mode = crate::transcript_mode::TranscriptMode::Terminal;
    app.local_settings.tui.suggestions.automatic = Some(false);
    let mut server =
        boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let started = server.start_thread(&app.config).await?;
    let parent = started.session.thread_id;
    start_question(&mut server, parent, "Parent question").await?;
    assert_eq!(
        wait_for_answer(&mut server, parent).await.status,
        TurnStatus::Completed
    );
    server.thread_set_name(parent, "Parent".into()).await?;
    app.enqueue_primary_thread_session(started.session, started.turns)
        .await?;
    boxed_future!(app.handle_start_side(
        tui,
        &mut server,
        parent,
        None,
        crate::app_event::SideStartMode::New,
    ))
    .await?;
    drain_app_events(app, tui, &mut server, events).await?;
    let child = app.side_thread_for_parent(parent).expect("new side chat");
    assert_eq!(app.threads.side_threads[&child].storage, storage);
    assert_eq!(app.active_thread_id(), Some(child));
    Ok((server, parent, child))
}

async fn check_side_chat_model(storage: SideChatStorage) -> Result<()> {
    use crate::app_server_session::ResumeModelSettings;
    use crossterm::event::KeyCode;

    let (mut app, mut events, _ops) = boxed_future!(make_test_app_with_channels()).await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let model = responses::start_mock_server().await;
    responses::mount_sse_once(
        &model,
        responses::sse(vec![responses::ev_completed("parent")]),
    )
    .await;
    let (mut server, parent, child) =
        open_side_chat(&mut app, &mut tui, &mut events, storage, &model.uri()).await?;
    crate::chatwidget::tests::helpers::set_test_model_catalog(
        &mut app.chat_widget,
        crate::test_support::TEST_MODEL_PRESETS.clone(),
    );
    let path = app.config.codex_home.join("config.toml");
    let defaults = std::fs::read(&path)?;
    app.chat_widget
        .apply_external_edit("/model gpt-5.5 --reasoning=high".into());
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert_eq!(app.chat_widget.current_model(), "gpt-5.5");
    let settings = next_thread_settings_updated(&mut server, child).await;
    app.enqueue_thread_notification(child, ServerNotification::ThreadSettingsUpdated(settings))
        .await?;
    let request = ask(&mut server, &model, child, "Side question").await?;
    assert_eq!(request.body_json()["model"], "gpt-5.5");
    assert_eq!(request.body_json()["reasoning"]["effort"], "high");
    assert_eq!(std::fs::read(&path)?, defaults);
    if storage == SideChatStorage::Attached {
        for (thread, expected) in [(parent, "mock-model"), (child, "gpt-5.5")] {
            boxed_future!(app.select_agent_thread(&mut tui, &mut server, thread)).await?;
            drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
            assert_eq!(app.active_thread_id(), Some(thread));
            assert_eq!(app.chat_widget.current_model(), expected);
        }
    }
    let original = ask(&mut server, &model, parent, "Parent follow-up").await?;
    assert_eq!(original.body_json()["model"], "mock-model");
    server.shutdown().await?;

    if storage == SideChatStorage::Attached {
        let mut reopened =
            boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
        let resumed = boxed_future!(reopened.resume_thread(
            &app.local_settings,
            app.config.clone(),
            child,
            ResumeModelSettings::PreserveSideConversation,
        ))
        .await?;
        assert_eq!(resumed.session.model, "gpt-5.5");
        assert_eq!(
            resumed.session.reasoning_effort,
            Some(ReasoningEffortConfig::High)
        );
        reopened.shutdown().await?;
    }
    Ok(())
}

fn assert_fork_instruction(request: &serde_json::Value, before: &str, after: &str) {
    let items = request["input"].as_array().expect("model input");
    let positions = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            item.to_string()
                .contains("This chat is a fork of another conversation.")
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let [index] = positions.as_slice() else {
        panic!("Expected one fork instruction, found {positions:?}");
    };
    assert_eq!(items[*index]["role"], "developer");
    assert!(
        items[..*index]
            .iter()
            .any(|item| item.to_string().contains(before))
    );
    assert!(
        items[*index + 1..]
            .iter()
            .any(|item| item.to_string().contains(after))
    );
}

#[test]
fn ag_regular_forks_instruct_only_the_new_chat() -> Result<()> {
    super::session_lifecycle_requests::run_embedded_tui_scenario(
        "regular-chat-fork",
        check_regular_chat_forks,
    )
}

async fn check_regular_chat_forks() -> Result<()> {
    let mut app = make_test_app().await;
    let tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, model, parent) = saved_chat_parent(&mut app, &tui).await?;
    for interactive in [true, false] {
        let child = if interactive {
            boxed_future!(server.fork_current_session(
                &app.local_settings,
                app.config.clone(),
                None,
                parent,
                false,
                None,
            ))
            .await?
        } else {
            boxed_future!(server.fork_thread(&app.local_settings, app.config.clone(), parent))
                .await?
        };
        let request = ask(&mut server, &model, child.session.thread_id, "New question").await?;
        assert_fork_instruction(&request.body_json(), "Main-only prompt", "New question");
    }
    let original = ask(&mut server, &model, parent, "Still working").await?;
    assert!(
        !original
            .body_json()
            .to_string()
            .contains("This chat is a fork")
    );
    server.shutdown().await?;
    Ok(())
}

#[test]
fn ag_side_chat_fork_opens_a_main_chat_and_closes_the_tab() -> Result<()> {
    super::session_lifecycle_requests::run_embedded_tui_scenario("side-chat-fork", async || {
        for storage in [SideChatStorage::Attached, SideChatStorage::Temporary] {
            for named in [false, true] {
                time::timeout(
                    Duration::from_secs(15),
                    check_side_chat_fork(storage, named),
                )
                .await??;
            }
        }
        Ok(())
    })
}

async fn check_side_chat_fork(storage: SideChatStorage, named: bool) -> Result<()> {
    use core_test_support::streaming_sse::StreamingSseChunk;
    use core_test_support::streaming_sse::start_streaming_sse_server;
    use tokio::sync::oneshot;

    let answer = |id: &str, gate| {
        vec![StreamingSseChunk {
            gate,
            body: responses::sse(vec![
                responses::ev_assistant_message(id, id),
                responses::ev_completed(id),
            ]),
        }]
    };
    let (finish_parent, parent_gate) = oneshot::channel();
    let (finish_side, side_gate) = oneshot::channel();
    let (model, _) = start_streaming_sse_server(vec![
        answer("Parent answer", None),
        answer("Side answer", None),
        answer("Later parent answer", Some(parent_gate)),
        answer("Late side answer", Some(side_gate)),
        answer("Follow-up answer", None),
        answer("Background answer", None),
        answer("Background completion", None),
        answer("Fork answer", None),
    ])
    .await;
    let (mut app, mut events, _ops) = boxed_future!(make_test_app_with_channels()).await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, parent, child) =
        open_side_chat(&mut app, &mut tui, &mut events, storage, model.uri()).await?;
    start_question(&mut server, child, "Side question").await?;
    assert_eq!(
        wait_for_answer(&mut server, child).await.status,
        TurnStatus::Completed
    );

    // Keep the parent busy while the side chat finishes its queue.
    let parent_turn = start_question(&mut server, parent, "Later parent question").await?;
    model.wait_for_request_count(3).await;
    start_question(&mut server, child, "Pending side question").await?;
    model.wait_for_request_count(4).await;
    while !app.chat_widget.is_agent_turn_running() {
        let event = server.next_event().await.expect("side turn started");
        app.handle_backend_event(&server, event).await;
        app.drain_active_thread_events(&mut tui).await?;
    }
    assert!(app.chat_widget.queue_user_message_with_options(
        "Queued follow-up".into(),
        crate::bottom_pane::QueuedInputAction::Plain,
        Vec::new(),
    ));
    let (old_command, command) = if named {
        ("/fork Independent", "/continue Independent")
    } else {
        ("/fork", "/continue")
    };
    app.chat_widget.apply_external_edit(old_command.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert_eq!(app.current_displayed_thread_id(), Some(child));
    assert!(app.threads.side_threads[&child].close_request.is_none());
    assert!(app.chat_widget.is_agent_turn_running());
    assert!(app.chat_widget.has_queued_follow_up_messages());
    assert!(
        app.transcript_cells
            .iter()
            .flat_map(|cell| cell.display_lines(/*width*/ 100))
            .any(|line| line
                .to_string()
                .contains("Use /continue to start a separate saved session."))
    );

    app.chat_widget.apply_external_edit(command.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert_eq!(app.active_thread_id(), Some(child));
    assert!(app.chat_widget.has_queued_follow_up_messages());
    // The first question used the server directly. Skip the separate title request on the follow-up.
    server.side_chat_fork_names.remove(&child);
    finish_side.send(()).expect("side reply still running");
    while app.active_thread_id() == Some(child) {
        tokio::select! {
            event = server.next_event() => {
                app.handle_backend_event(&server, event.expect("side chat event")).await;
                app.drain_active_thread_events(&mut tui).await?;
            }
            event = events.recv() => {
                boxed_future!(app.handle_event(&mut tui, &mut server, event.expect("app event"))).await?;
            }
        }
        app.chat_widget.pre_draw_tick();
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    }
    let fork = app.active_thread_id().expect("forked chat");
    assert_ne!(fork, child);
    assert_ne!(fork, parent);
    while app.threads.side_threads.contains_key(&child) {
        let event = events.recv().await.expect("side chat cleanup");
        if let AppEvent::SideChatRemovalFinished { result, .. } = &event {
            assert!(result.is_ok(), "{result:?}");
        }
        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
    }
    assert!(!app.chat_widget.has_unsent_input());
    assert!(!app.chat_widget.side_conversation_active());
    let thread = server.thread_read(fork, /*include_turns*/ false).await?;
    assert_eq!(thread.forked_from_id, Some(child.to_string()));
    assert_eq!(
        thread.thread_source,
        Some(codex_app_server_protocol::ThreadSource::User)
    );
    assert!(!thread.ephemeral);
    assert_eq!(thread.attached_to_thread_id, None);
    if named {
        assert_eq!(thread.name.as_deref(), Some("Independent"));
    }
    if storage == SideChatStorage::Attached {
        let saved = server
            .list_saved_side_chats(parent, app.config.codex_home.as_path())
            .await?;
        assert!(saved.iter().any(|side| side.id == child));
    }
    let transcript = app
        .transcript_cells
        .iter()
        .flat_map(|cell| cell.display_lines(/*width*/ 100))
        .map(|line| line.to_string())
        .collect::<String>();
    for message in [
        "Parent question",
        "Parent answer",
        "Side question",
        "Side answer",
        "Late side answer",
        "Queued follow-up",
        "Follow-up answer",
    ] {
        assert_eq!(transcript.matches(message).count(), 1, "{transcript}");
    }
    assert!(!transcript.contains("Later parent question"));
    finish_parent.send(()).expect("parent still running");
    let completed = wait_for_answer(&mut server, parent).await;
    assert_eq!(completed.id, parent_turn.id);
    assert_eq!(completed.status, TurnStatus::Completed);
    server.shutdown().await?;

    let mut reopened =
        boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    boxed_future!(reopened.resume_thread(
        &app.local_settings,
        app.config.clone(),
        fork,
        crate::app_server_session::ResumeModelSettings::PreserveExistingThread,
    ))
    .await?;
    start_question(&mut reopened, fork, "Continue independently").await?;
    let turn = wait_for_answer(&mut reopened, fork).await;
    let requests = model.requests().await;
    assert_eq!(
        turn.status,
        TurnStatus::Completed,
        "{:?} after {} requests in {storage:?}, named={named}",
        turn.error,
        requests.len()
    );
    let resumed = requests
        .iter()
        .rev()
        .find(|body| String::from_utf8_lossy(body).contains("Continue independently"))
        .expect("model request from the resumed session");
    let request = serde_json::from_slice::<serde_json::Value>(resumed)?;
    assert_fork_instruction(&request, "Follow-up answer", "Continue independently");
    for previous in requests.iter().take_while(|body| *body != resumed) {
        assert!(!String::from_utf8_lossy(previous).contains("This chat is a fork"));
    }
    let input = request["input"].to_string();
    for message in [
        "Parent question",
        "Side question",
        "Follow-up answer",
        "Continue independently",
    ] {
        assert!(input.contains(message), "{message}");
    }
    for excluded in [
        "<side_conversation>",
        "Side conversation boundary.",
        "You are in a side conversation",
        "Later parent question",
    ] {
        assert!(!input.contains(excluded), "{excluded}");
    }
    reopened.shutdown().await?;
    model.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn temporary_side_chat_sends_policy_on_its_first_request() -> Result<()> {
    check_side_chat_first_request(SideChatStorage::Temporary).await
}

#[tokio::test]
async fn saved_side_chats_preserve_the_parent_prefix_and_retire_persistent_mode() -> Result<()> {
    check_side_chat_first_request(SideChatStorage::Attached).await
}

async fn check_side_chat_first_request(storage: SideChatStorage) -> Result<()> {
    let mut app = make_test_app().await;
    let model = responses::start_mock_server().await;
    let mut info = codex_models_manager::model_info::model_info_from_slug("mock-model");
    info.supports_reasoning_effort_updates = true;
    info.use_responses_lite = true;
    info.default_reasoning_level = Some(ReasoningEffortConfig::Low);
    let catalog = app.config.codex_home.as_path().join("catalog.json");
    std::fs::write(&catalog, serde_json::to_vec(&json!({"models": [info]}))?)?;
    app_test_support::MockResponsesConfig::new(&model.uri())
        .with_model("custom/mock-model")
        .with_provider_name("OpenAI")
        .with_provider_config("supports_websockets = false")
        .with_root_config(&format!("model_catalog_json = {catalog:?}"))
        .with_root_config("model_reasoning_effort = 'persistent'")
        .write(&app.config.codex_home)?;
    app.config = app
        .rebuild_config_for_cwd(app.config.cwd.to_path_buf())
        .await?;
    let mut server = crate::start_embedded_app_server_for_picker(&app.config).await?;
    let started = server.start_thread(&app.config).await?;
    let parent = started.session.thread_id;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.replace_chat_widget_with_app_server_thread(
        &mut tui,
        started,
        ThreadAttachPresentation::SessionLineage,
        /*initial_user_message*/ None,
    )
    .await?;
    let parent_request = ask(&mut server, &model, parent, "Parent question").await?;
    assert!(
        parent_request
            .message_input_texts("developer")
            .iter()
            .any(|text| text.starts_with("<persistent_mode>"))
    );

    assert_eq!(
        parent_request.body_json()["reasoning"]["effort"],
        "disabled"
    );
    let fork = server
        .sidebar_fork(
            app.local_settings.clone(),
            app.side_fork_config(),
            /*parent_permissions*/ None,
            parent,
            /*profile*/ None,
            storage,
        )
        .await?;
    assert_eq!(fork.storage, storage);
    fork.boundary.expect("side-chat context injection");
    assert_eq!(fork.thread.session.reasoning_effort, None);
    let child = ask(
        &mut server,
        &model,
        fork.thread.session.thread_id,
        "Side question",
    )
    .await?;
    assert_eq!(child.body_json()["reasoning"]["effort"], "disabled");
    assert!(child.input().starts_with(&parent_request.input()));
    assert_eq!(
        child.inputs_of_type("configuration_update"),
        vec![json!({"type": "configuration_update", "reasoning": {"effort": "low"}})]
    );
    let instructions = child.message_input_texts("developer");
    assert!(instructions.iter().any(|text| {
        text.contains("The previously provided persistent-mode instructions no longer apply.")
    }));
    let policy = instructions
        .iter()
        .find(|text| text.contains("<side_conversation>"))
        .expect("first child request must contain the side-chat developer policy");
    // [ag] Both storage modes must identify the chat that opened this side chat.
    assert!(policy.contains(&format!("read_thread with {parent} as threadId")));
    assert!(policy.contains("list_threads"));
    assert!(policy.contains("send_message_to_thread only when the user explicitly asks"));
    if storage == SideChatStorage::Temporary {
        assert!(policy.contains("Scheduled updates"));
        assert!(policy.contains("main conversation without calling create_worktree"));
    }
    assert!(
        child
            .message_input_texts("user")
            .iter()
            .any(|text| text.starts_with("Side conversation boundary."))
    );

    // A resumed parent can have no saved effort even when config.toml selects Persistent.
    app.chat_widget.set_reasoning_effort(/*effort*/ None);
    let unset = server
        .sidebar_fork(
            app.local_settings.clone(),
            app.side_fork_config(),
            /*parent_permissions*/ None,
            parent,
            /*profile*/ None,
            storage,
        )
        .await?;
    assert_eq!(unset.thread.session.reasoning_effort, None);
    server.shutdown().await?;
    Ok(())
}

async fn missing_side_chat_with_queued_input(
    app: &mut App,
    tui: &mut crate::tui::Tui,
    events: &mut UnboundedReceiver<AppEvent>,
) -> Result<(AppServerSession, ThreadId, ThreadId)> {
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    let primary = server.start_thread(&app.config).await?;
    let parent = primary.session.thread_id;
    app.enqueue_primary_thread_session(primary.session, primary.turns)
        .await?;
    // The client still has the tab, but the server cannot find this thread.
    let child = ThreadId::new();
    let channel = ThreadEventChannel::new(/*capacity*/ 1);
    channel.store.lock().await.set_session(
        test_thread_session(child, app.config.cwd.to_path_buf()),
        Vec::new(),
    );
    app.threads.thread_event_channels.insert(child, channel);
    app.threads
        .side_threads
        .insert(child, SideThreadState::new(parent));
    app.select_agent_thread(tui, &mut server, child).await?;
    drain_app_events(app, tui, &mut server, events).await?;
    app.chat_widget
        .set_queue_autosend_suppressed(/*suppressed*/ true);
    assert!(app.chat_widget.queue_user_message_with_options(
        "queued follow-up".into(),
        crate::bottom_pane::QueuedInputAction::Plain,
        Vec::new(),
    ));
    Ok((server, parent, child))
}

#[tokio::test]
async fn ag_failed_side_chat_fork_preserves_queued_input() -> Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, _, child) = boxed_future!(missing_side_chat_with_queued_input(
        &mut app,
        &mut tui,
        &mut events
    ))
    .await?;
    for waiting in [true, false] {
        app.chat_widget.insert_str("/continue");
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        let pane = crate::chatwidget::tests::render_bottom_popup(&app.chat_widget, 64);
        assert_eq!(pane.contains("Waiting for the reply"), waiting, "{pane}");
        assert_eq!(pane.contains("Enter /continue again"), waiting, "{pane}");
        assert!(
            !app.transcript_cells
                .iter()
                .flat_map(|cell| cell.display_lines(120))
                .any(|line| line.to_string().contains("Waiting for the reply"))
        );
    }
    assert!(
        app.transcript_cells
            .iter()
            .flat_map(|cell| cell.display_lines(100))
            .any(|line| line.to_string().contains("Canceled /continue"))
    );
    assert!(app.chat_widget.has_queued_follow_up_messages());
    app.app_event_tx
        .send(AppEvent::ForkCurrentSession { name: None });
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert!(
        app.transcript_cells
            .iter()
            .flat_map(|cell| cell.display_lines(/*width*/ 100))
            .any(|line| line.to_string().contains("Failed to fork"))
    );
    assert_eq!(app.current_displayed_thread_id(), Some(child));
    assert!(app.threads.side_threads[&child].close_request.is_none());
    assert!(app.chat_widget.has_queued_follow_up_messages());
    server.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn temporary_side_archive_warns_about_queued_input_and_keeps_chat_on_failure() -> Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, parent, child) = boxed_future!(missing_side_chat_with_queued_input(
        &mut app,
        &mut tui,
        &mut events
    ))
    .await?;
    app.chat_widget.insert_str("/archive");
    boxed_future!(app.handle_tui_event(
        &mut tui,
        &mut server,
        TuiEvent::Key(KeyCode::Enter.into())
    ))
    .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    // Isolate the wrapped warning from the queued message behind the dialog.
    let dialog = app.chat_widget.centered_dialog().expect("archive dialog");
    let area = Rect::new(
        /*x*/ 0,
        /*y*/ 0,
        /*width*/ 80,
        dialog.desired_height(/*width*/ 80),
    );
    let mut buffer = Buffer::empty(area);
    dialog.render(area, &mut buffer);
    let warning = buffer_text(&buffer)
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.starts_with("This will "))
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    insta::assert_snapshot!(warning, @"This will discard unsent input and lose this temporary chat’s history.");
    app.chat_widget.handle_key_event(KeyCode::Down.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    loop {
        let event = time::timeout(Duration::from_secs(/*secs*/ 5), events.recv())
            .await?
            .expect("cleanup result");
        let finished =
            matches!(&event, AppEvent::SideChatRemovalFinished { target, .. } if *target == child);
        if let AppEvent::SideChatRemovalFinished { result, .. } = &event {
            assert!(result.as_ref().unwrap_err().contains("Failed to interrupt"));
        }
        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
        if finished {
            break;
        }
    }
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    assert!(app.threads.side_threads[&child].close_request.is_none());
    assert!(!app.threads.abandoned_side_threads.contains(&child));
    assert!(
        app.threads.thread_event_channels[&child]
            .store
            .lock()
            .await
            .input_state
            .as_ref()
            .unwrap()
            .has_unsent_input()
    );
    app.select_agent_thread(&mut tui, &mut server, child)
        .await?;
    assert_eq!(app.current_displayed_thread_id(), Some(child));
    server.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_side_chat_title_uses_only_its_first_direct_input() -> Result<()> {
    let question = "Why is CI failing on Windows?";
    let pixel = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    let image = crate::chatwidget::UserMessage {
        remote_image_urls: vec![pixel.into()],
        .."".into()
    };
    let mut labels = Vec::new();
    for message in [question.into(), image] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        let model = responses::start_mock_server().await;
        app_test_support::MockResponsesConfig::new(&model.uri())
            .enable_feature(Feature::TuiWorkspace)
            .write(&app.config.codex_home)?;
        app.config = app
            .rebuild_config_for_cwd(app.config.cwd.to_path_buf())
            .await?;
        let mut server = crate::start_embedded_app_server_for_picker(&app.config).await?;
        let started = server.start_thread(&app.config).await?;
        let parent = started.session.thread_id;
        ask(&mut server, &model, parent, "Prepare a release").await?;
        server
            .thread_set_name(parent, "Release plan".into())
            .await?;
        app.enqueue_primary_thread_session(started.session, started.turns)
            .await?;
        enable_side_retention(&mut app)?;
        let mut tui = crate::tui::test_support::make_test_tui()?;
        tui.set_owned_screen(/*owned*/ true)?;
        let title_prompt = crate::app::thread_title::thread_title_prompt(question);
        responses::mount_response_handler(&model, move |request| {
            let answer = if request.message_input_texts("user").contains(&title_prompt) {
                r#"{"title":"windows-ci-failure"}"#
            } else {
                "Answer"
            };
            responses::sse_response(responses::sse(vec![
                responses::ev_assistant_message("reply", answer),
                responses::ev_completed("done"),
            ]))
        })
        .await;
        Box::pin(app.handle_start_side(
            &mut tui,
            &mut server,
            parent,
            Some(message),
            crate::app_event::SideStartMode::New,
        ))
        .await?;

        time::timeout(Duration::from_secs(15), async {
            let mut child_finished = false;
            while !child_finished || !app.threads.pending_thread_titles.is_empty() {
                tokio::select! {
                    Some(event) = events.recv() => {
                        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
                    }
                    Some(event) = server.next_event() => {
                        if let AppServerEvent::ServerNotification(n) = &event.event
                            && let ServerNotification::TurnCompleted(turn) = n.as_ref()
                            && app.side_thread_for_parent(parent)
                                .is_some_and(|id| id.to_string() == turn.thread_id)
                        {
                            child_finished = true;
                        }
                        app.handle_backend_event(&server, event).await;
                    }
                }
            }
            Ok::<_, color_eyre::Report>(())
        })
        .await??;
        let saved = server
            .list_saved_side_chats(parent, app.config.codex_home.as_path())
            .await?;
        let [child] = saved.as_slice() else {
            panic!("expected one saved side chat")
        };
        assert!(!server.side_chat_fork_names.contains_key(&child.id));
        labels.push(side_chat_label(child).unwrap().to_owned());
        let parent = server.thread_read(parent, /*include_turns*/ false).await?;
        assert_eq!(parent.name.as_deref(), Some("Release plan"));
        server.shutdown().await?;
    }
    insta::assert_snapshot!(labels.join("\n"), @r"
    windows-ci-failure
    [Image]
    ");
    Ok(())
}

async fn saved_chat_parent(
    app: &mut App,
    tui: &crate::tui::Tui,
) -> Result<(AppServerSession, wiremock::MockServer, ThreadId)> {
    let model = responses::start_mock_server().await;
    app_test_support::MockResponsesConfig::new(&model.uri())
        .enable_feature(Feature::TuiWorkspace)
        .write(&app.config.codex_home)?;
    app.config = app
        .rebuild_config_for_cwd(app.config.cwd.to_path_buf())
        .await?;
    app.local_settings = app.local_settings.clone().for_tui(tui);
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let parent = server.start_thread(&app.config).await?.session.thread_id;
    ask(&mut server, &model, parent, "Main-only prompt").await?;
    server.thread_set_name(parent, "Main plan".into()).await?;
    Ok((server, model, parent))
}

async fn fork_saved_chat(
    app: &App,
    server: &mut AppServerSession,
    parent: ThreadId,
) -> Result<ThreadId> {
    let fork = server
        .sidebar_fork(
            app.local_settings.clone(),
            app.config.clone(),
            /*parent_permissions*/ None,
            parent,
            /*profile*/ None,
            SideChatStorage::Attached,
        )
        .await?;
    fork.boundary.expect("saved side chat");
    Ok(fork.thread.session.thread_id)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parked_side_chat_finishes_on_its_original_backend() -> Result<()> {
    check_background_side_chat(SideDeparture::Parent).await?;
    check_background_side_chat(SideDeparture::ParkedFork).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lagged_side_chat_buffers_updates_without_changing_the_detached_editor() -> Result<()> {
    check_background_side_chat(SideDeparture::Lagged).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_side_history_page_survives_another_backends_reconnect() -> Result<()> {
    check_background_side_chat(SideDeparture::Reconnected).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leaving_a_selected_side_for_another_root_preserves_its_editor() -> Result<()> {
    check_background_side_chat(SideDeparture::Child).await
}

enum SideDeparture {
    ParkedFork,
    Parent,
    Child,
    Lagged,
    Reconnected,
}

async fn check_background_side_chat(departure: SideDeparture) -> Result<()> {
    use crate::app::backend_sessions::BackendSessions;

    let parked = matches!(departure, SideDeparture::ParkedFork);
    let reconnected = matches!(departure, SideDeparture::Reconnected);
    let lagged = matches!(departure, SideDeparture::Lagged);
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(/*owned*/ true)?;
    let (other, model, destination) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    let mut source = crate::start_embedded_app_server_for_picker(&app.config).await?;
    let owner = source.backend_id();
    let other_owner = other.backend_id();
    app.bind_test_backend(owner);
    app.backend_registry.connect(&source);
    app.backend_registry.connect(&other);
    let started = source.start_thread(&app.config).await?;
    let parent = started.session.thread_id;
    ask(&mut source, &model, parent, "Parent").await?;
    app.claim_thread_owner(owner.thread(parent))?;
    app.enqueue_primary_thread_session(started.session, started.turns)
        .await?;
    enable_side_retention(&mut app)?;
    if reconnected {
        // Fork in inline mode for a temporary child with no persisted history.
        tui.set_owned_screen(/*owned*/ false)?;
    }
    Box::pin(app.handle_start_side(
        &mut tui,
        &mut source,
        parent,
        /*user_message*/ None,
        crate::app_event::SideStartMode::New,
    ))
    .await?;
    while app.side_thread_for_parent(parent).is_none() {
        let event = time::timeout(Duration::from_secs(5), events.recv())
            .await?
            .expect("side creation");
        if parked && matches!(event, AppEvent::SideCreated { .. }) {
            app.bind_test_backend(other_owner);
            let mut old = source.request_view();
            app.install_reconnected_session(&mut old, source, /*archived_thread*/ None)
                .await;
            source = old;
            app.bind_test_backend(owner);
            app.recover_parked_fork(parent).await;
            boxed_future!(app.handle_event(&mut tui, &mut source, event)).await?;
            let child = app.side_thread_for_parent(parent).expect("recovered side");
            assert_eq!(app.active_thread_id(), Some(parent));
            assert!(app.should_attach_live_thread_for_selection(child));
            app.step_sidebar_tab(&mut tui, &mut source, /*step*/ 1)
                .await?;
            assert!(!app.should_attach_live_thread_for_selection(child));
            break;
        }
        boxed_future!(app.handle_event(&mut tui, &mut source, event)).await?;
    }
    let child = app.side_thread_for_parent(parent).unwrap();
    drain_app_events(&mut app, &mut tui, &mut source, &mut events).await?;
    app.chat_widget.insert_str("side draft");
    let original = app.chat_widget.event_sender().clone();
    if reconnected {
        assert_eq!(
            app.threads.side_threads[&child].storage,
            SideChatStorage::Temporary
        );
        tui.set_owned_screen(/*owned*/ true)?;
    }
    // Give the short side transcript an older cursor and hold its reply across the switch.
    let history = codex_app_server_protocol::ThreadRevertResponse {
        thread: source.thread_read(child, /*include_turns*/ false).await?,
        turns_backwards_cursor: None,
        items_backwards_cursor: Some("older".to_string()),
    };
    source
        .refresh_reverted_history(child, &history, &mut [])
        .await?;
    let completed = {
        let mut store = app.threads.thread_event_channels[&child].store.lock().await;
        let older = test_turn("older-turn", TurnStatus::Completed, Vec::new());
        store.turns.insert(/*index*/ 0, older);
        store.recap_progress().completed_turns
    };
    let entry = serde_json::from_value(serde_json::json!({
        "turnId":"older-turn",
        "item":{"type":"agentMessage","id":"older-item","text":"Earlier side reply"}
    }))?;
    let page = AppEvent::OlderThreadHistoryLoaded {
        key: owner.thread(child),
        cursor: source.begin_older_history_page(child).unwrap(),
        result: Ok(codex_app_server_protocol::ThreadItemsListResponse {
            data: vec![entry],
            next_cursor: None,
            backwards_cursor: None,
        }),
    };
    if !matches!(departure, SideDeparture::Child) {
        app.select_agent_thread(&mut tui, &mut source, parent)
            .await?;
        drain_app_events(&mut app, &mut tui, &mut source, &mut events).await?;
    }
    app.enqueue_thread_notification(child, turn_started_notification(child, "side-turn"))
        .await?;
    app.drain_active_thread_events(&mut tui).await?;

    let target = |backend_id, thread_id| crate::resume_picker::SessionTarget {
        backend_id,
        thread_id,
        path: None,
        cwd: None,
        history_mode: None,
    };
    let mut backends = BackendSessions::from_initial(source, vec![other]);
    backends
        .settings
        .insert(other_owner, app.backend_settings());
    app.resume_backend_session(&mut tui, &mut backends, target(other_owner, destination))
        .await?;
    assert_eq!(app.current_displayed_thread_id(), Some(destination));
    let callback = |text: &str| {
        original.send(AppEvent::InsertHistoryCell(Box::new(
            crate::history_cell::PlainHistoryCell::new(vec![text.to_owned().into()]),
        )));
    };
    if reconnected {
        callback("Queued side callback");
        app.rotate_event_receiver(&mut events);
        let view = app.thread_views.get(owner.thread(child)).unwrap();
        assert!(view.chat_widget.is_agent_turn_running());
        app.threads.thread_event_channels[&child]
            .store
            .lock()
            .await
            .capacity = 1;
        callback("Late side callback");
    }
    let slot = backends.slot(owner).unwrap();
    let source = backends.session_at(slot);
    let gap = lagged.then_some(AppServerEvent::Lagged { skipped: 1 });
    let apps = matches!(departure, SideDeparture::Parent).then(|| {
        AppServerEvent::ServerNotification(Box::new(ServerNotification::AppListUpdated(
            codex_app_server_protocol::AppListUpdatedNotification { data: vec![] },
        )))
    });
    let notifications = [
        agent_message_delta_notification(child, "side-turn", "reply", "Side answer\n"),
        turn_completed_notification(child, "side-turn", TurnStatus::Completed),
    ]
    .map(|notification| AppServerEvent::ServerNotification(Box::new(notification)));
    for event in gap.into_iter().chain(apps).chain(notifications) {
        app.handle_polled_backend_event(
            source,
            AppServerSessionEvent {
                backend_id: owner,
                event,
            },
        )
        .await;
    }
    let source = backends.session_at_mut(slot);
    app.reconnect.offline = reconnected;
    Box::pin(app.handle_event(&mut tui, source, page)).await?;
    app.reconnect.offline = false;
    assert!(source.pending_older_history_cursor(child).is_none());
    if lagged {
        assert!(source.take_deferred_history_page(child).is_none());
    }
    let other = backends.session_at_mut(backends.registered_slot(app.selected_backend_id()));
    drain_app_events(&mut app, &mut tui, other, &mut events).await?;
    let answers = |view: &ThreadView, text: &str| {
        view.transcript_cells
            .iter()
            .flat_map(|cell| cell.raw_lines())
            .filter(|line| line.to_string().contains(text))
            .count()
    };
    assert_eq!(answers(&app, "Side answer"), 0);
    assert_eq!(answers(&app, "Earlier side reply"), 0);
    let channel = &app.threads.thread_event_channels[&child];
    {
        let store = channel.store.lock().await;
        assert_eq!(store.active_turn_id(), None);
        assert_eq!(store.recap_progress().completed_turns, completed + 1);
    }
    let view = app.thread_views.get(owner.thread(child)).unwrap();
    assert!(!view.chat_widget.is_agent_turn_running());
    if lagged {
        assert!(!view.receives_from(&channel.store));
        assert_eq!(answers(view, "Side answer"), 0);
        backends.shutdown().await?;
        return Ok(());
    }

    assert_eq!(answers(view, "Side answer"), 1);
    app.resume_backend_session(&mut tui, &mut backends, target(owner, parent))
        .await?;
    let source = backends.session_at_mut(slot);
    drain_app_events(&mut app, &mut tui, source, &mut events).await?;
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    assert_eq!(
        answers(app.view_for_thread(child).unwrap(), "Earlier side reply"),
        1
    );
    assert!(!source.has_older_history(child));
    app.select_agent_thread(&mut tui, source, child).await?;
    drain_app_events(&mut app, &mut tui, source, &mut events).await?;
    assert_eq!(app.current_displayed_thread_id(), Some(child));
    assert_eq!(answers(&app, "Side answer"), 1);
    assert_eq!(app.chat_widget.view_id(), original.view_id());
    if reconnected {
        let callbacks = app
            .transcript_cells
            .iter()
            .flat_map(|cell| cell.raw_lines())
            .map(|line| line.to_string())
            .filter(|line| line.contains("side callback"))
            .collect::<Vec<_>>();
        assert_eq!(callbacks, ["Queued side callback", "Late side callback"]);
    }
    assert_eq!(answers(&app, "Earlier side reply"), 1);
    assert!(!source.has_older_history(child));
    assert_eq!(app.chat_widget.composer_text_with_pending(), "side draft");
    assert!(!app.chat_widget.is_agent_turn_running());
    backends.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn reopening_a_saved_side_chat_restores_search_only_on_cold_resume() -> Result<()> {
    use super::session_lifecycle_requests::recorded_params;
    use super::session_lifecycle_requests::start_recording_app_server;
    use crate::app_server_session::ResumeModelSettings;

    let mut app = make_test_app().await;
    app.cli_kv_overrides
        .push(("web_search".into(), "live".into()));
    let tui = crate::tui::test_support::make_test_tui()?;
    let (mut original, model, parent) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    let child = fork_saved_chat(&app, &mut original, parent).await?;
    ask(&mut original, &model, child, "Side question").await?;
    original.shutdown().await?;

    let (mut server, requests, proxy) = Box::pin(start_recording_app_server(
        &app.config,
        /*blocked_thread_list*/ None,
        /*failed_thread_name*/ None,
    ))
    .await?;
    // Reopen the saved side chat, then return to the offscreen main conversation.
    Box::pin(server.resume_thread(
        &app.local_settings,
        app.config.clone(),
        child,
        ResumeModelSettings::PreserveSideConversation,
    ))
    .await?;
    app.bind_task_root(parent);
    app.threads.side_threads.insert(
        child,
        SideThreadState {
            storage: SideChatStorage::Attached,
            ..SideThreadState::new(parent)
        },
    );
    for thread_id in [parent, child] {
        app.ensure_thread_channel(thread_id).mark_replay_only();
        assert!(Box::pin(app.attach_live_thread_for_selection(&mut server, thread_id)).await?);
    }
    let resumes = recorded_params(&requests, "thread/resume");
    let live = serde_json::json!({"web_search": "live"});
    assert_eq!(
        resumes
            .iter()
            .map(|params| params["config"].clone())
            .collect::<Vec<_>>(),
        vec![live.clone(), live, serde_json::Value::Null],
    );
    server.shutdown().await?;
    proxy.await??;
    Ok(())
}

#[tokio::test]
async fn pending_scrollback_switch_keeps_pasted_input_in_the_source_draft() -> Result<()> {
    let (mut app, mut events, mut ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, _model, parent) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    let child = fork_saved_chat(&app, &mut server, parent).await?;
    app.bind_thread_view(Some(parent));
    app.configure_test_thread_quiet(parent);
    while ops.try_recv().is_ok() {}

    let draft = "Check the build";
    let cycle = TuiEvent::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::CONTROL));
    let enter = TuiEvent::Key(KeyCode::Enter.into());
    for event in [cycle, TuiEvent::Paste(draft.into()), enter.clone()] {
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, event)).await?;
    }
    assert_eq!(app.chat_widget.composer_text_with_pending(), draft);
    let size = Size::new(/*width*/ 48, /*height*/ 12);
    let discovering = side_frame(&mut app, &mut tui, size)?;

    // Apply the list, but hold the attachment completion until after Esc.
    while app.sidebar().unwrap().discovery.request().is_some() {
        let event = events.recv().await.expect("saved chat list");
        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
    }
    assert_eq!(
        app.sidebar()
            .unwrap()
            .opening
            .as_ref()
            .unwrap()
            .target
            .child,
        child
    );
    for key in [KeyCode::Enter, KeyCode::Tab] {
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(key.into())))
            .await?;
    }
    assert_eq!(app.chat_widget.composer_text_with_pending(), draft);
    assert!(
        !std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::UserTurn { .. }))
    );
    let attaching = side_frame(&mut app, &mut tui, size)?;
    assert_eq!(discovering, attaching);
    insta::assert_snapshot!(normalize_snapshot_paths(attaching.trim()), @"
    › Check the build

      gpt-test default · /tmp/project
      Switching chats… · esc to cancel
    ");

    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(KeyCode::Esc.into())))
        .await?;
    loop {
        let event = app
            .saved_openings
            .next_event(&mut events)
            .await
            .expect("prepared chat");
        let prepared = matches!(event, AppEvent::SavedChatPrepared { .. });
        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
        if prepared {
            break;
        }
    }
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    assert_eq!(app.chat_widget.composer_text_with_pending(), draft);
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, enter)).await?;
    assert!(matches!(ops.try_recv()?, Op::UserTurn { .. }));
    server.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn scrollback_cycles_saved_side_chats_after_resume() -> Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let (mut server, model, parent) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    let mut children = Vec::new();
    let chats = [
        ("Build checks", "First side prompt"),
        ("Release notes", "Second side prompt"),
    ];
    for (title, prompt) in chats {
        let child = fork_saved_chat(&app, &mut server, parent).await?;
        ask(&mut server, &model, child, prompt).await?;
        server.thread_set_name(child, title.into()).await?;
        children.push(child);
    }
    server.shutdown().await?;

    let cycle = TuiEvent::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::CONTROL));
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let resumed = server
        .resume_thread(
            &app.local_settings,
            app.config.clone(),
            parent,
            crate::app_server_session::ResumeModelSettings::PreserveExistingThread,
        )
        .await?;
    app.enqueue_primary_thread_session(resumed.session, resumed.turns)
        .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;

    app.config.features.enable(Feature::TuiDots)?;
    app.threads.dots.memberships.insert(parent, "room".into());
    let unarchive = || {
        AppServerEvent::ServerNotification(Box::new(ServerNotification::ThreadUnarchived(
            codex_app_server_protocol::ThreadUnarchivedNotification {
                thread_id: children[0].to_string(),
            },
        )))
    };

    // Join the initial list. A change on a parked backend retires that request.
    app.refresh_saved_chats(&server, parent);
    let stale = app.sidebar().unwrap().discovery.request().unwrap();
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, cycle.clone())).await?;
    assert!(app.chat_widget.opening_dot.is_none());
    assert_eq!(app.sidebar().unwrap().discovery.request(), Some(stale));
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    app.bind_test_backend(crate::backend_id::BackendId::new());
    app.handle_polled_backend_event(
        &server,
        AppServerSessionEvent {
            backend_id: server.backend_id(),
            event: unarchive(),
        },
    )
    .await;
    assert_eq!(app.sidebar().unwrap().discovery.request(), None);

    // On the displayed backend the same change retries the cycle. Esc cancels it.
    app.bind_test_backend(server.backend_id());
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, cycle.clone())).await?;
    let stale = app.sidebar().unwrap().discovery.request().unwrap();
    app.handle_app_server_event(&server, unarchive()).await;
    assert_ne!(app.sidebar().unwrap().discovery.request(), Some(stale));
    assert!(matches!(
        app.sidebar().unwrap().discovery,
        crate::sidebar_chooser::Discovery::Loading { cycle: true, .. }
    ));
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Key(KeyCode::Esc.into())))
        .await?;
    while app.sidebar().unwrap().discovery.request().is_some() {
        let event = events
            .recv()
            .await
            .expect("replacement saved side chat list");
        boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
    }
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    assert!(app.sidebar().unwrap().opening.is_none());

    // A new fork from another client must enter the next cycle without a notification.
    let mut other_client = server.request_view();
    let empty = fork_saved_chat(&app, &mut other_client, parent).await?;
    let mut footers = Vec::new();
    let draft = "Main draft";
    for (expected, details) in children
        .into_iter()
        .zip(chats.map(Some))
        .chain([(empty, None)])
    {
        let origin = app.current_displayed_thread_id();
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, cycle.clone())).await?;
        assert_eq!(app.current_displayed_thread_id(), origin);
        if origin == Some(parent) {
            boxed_future!(app.handle_tui_event(
                &mut tui,
                &mut server,
                TuiEvent::Paste(draft.into())
            ))
            .await?;
        }
        while app.current_displayed_thread_id() != Some(expected) {
            let event = time::timeout(
                Duration::from_secs(15),
                app.saved_openings.next_event(&mut events),
            )
            .await?
            .expect("saved side chat response");
            boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
        }
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        assert!(app.chat_widget.composer_text_with_pending().is_empty());
        if let Some((title, prompt)) = details {
            assert_eq!(app.chat_widget.thread_name().as_deref(), Some(title));
            let transcript = app
                .transcript_cells
                .iter()
                .flat_map(|cell| cell.display_lines(/*width*/ 100))
                .map(|row| row.to_string())
                .collect::<String>();
            assert!(transcript.contains(prompt) && !transcript.contains("Main-only prompt"));
            // The second chat has a draft, so Ctrl+C would clear it instead of leaving.
            if !footers.is_empty() {
                app.chat_widget.insert_str("draft");
            }
            let footer = render_bottom_popup(&app.chat_widget, /*width*/ 120);
            let (_, side_footer) = footer.split_once("Side ").expect("side chat footer");
            footers.push(side_footer.lines().next().unwrap().trim().to_string());
        }
    }
    // An explicit rename supersedes the inherited title even if the text matches.
    assert_eq!(
        server.side_chat_fork_names[&empty].as_deref(),
        Some("Main plan")
    );
    other_client
        .thread_set_name(empty, "Main plan".into())
        .await?;
    time::timeout(Duration::from_secs(15), async {
        while server.side_chat_fork_names.contains_key(&empty) {
            server.next_event().await.expect("rename notification");
        }
    })
    .await?;
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, cycle.clone())).await?;
    let id = app
        .chat_widget
        .opening_dot
        .as_ref()
        .expect("cycle to Dot")
        .generation;
    boxed_future!(app.handle_dot(
        &mut tui,
        &mut server,
        crate::dot::Event::Loaded(id, Ok(None))
    ))
    .await?;
    assert_eq!(app.current_displayed_thread_id(), Some(parent));
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert_eq!(app.chat_widget.composer_text_with_pending(), draft);
    assert!(!tui.is_alt_screen_active());
    insta::assert_snapshot!(footers.join("\n"), @"
    1/3 from main · ⌃/ to cycle · ⌃c to stop & leave
    2/3 from main · ⌃/ to cycle
    ");
    server.shutdown().await?;
    Ok(())
}

#[tokio::test]
async fn overview_delete_removes_only_verified_saved_side_chats() -> Result<()> {
    let mut app = make_test_app().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.pause_events();
    let (mut server, _model, parent) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    let saved = fork_saved_chat(&app, &mut server, parent).await?;
    let delete = || AppEvent::RunAgentsOverviewAction {
        thread_id: parent,
        action: AgentsOverviewAction::Delete,
    };
    for attach_to_source in [true, false] {
        let other: codex_app_server_protocol::ThreadForkResponse = server
            .request_handle()
            .request_typed(ClientRequest::ThreadFork {
                request_id: server.next_request_id(),
                params: codex_app_server_protocol::ThreadForkParams {
                    thread_id: parent.to_string(),
                    attach_to_source,
                    exclude_turns: true,
                    ..Default::default()
                },
            })
            .await?;
        let other = ThreadId::from_string(&other.thread.id)?;
        Box::pin(app.handle_event(&mut tui, &mut server, delete())).await?;
        for id in [parent, saved, other] {
            server.thread_read(id, /*include_turns*/ false).await?;
        }
        server.thread_delete(other).await?;
    }

    Box::pin(app.handle_event(&mut tui, &mut server, delete())).await?;
    for id in [parent, saved] {
        let error = server
            .thread_read(id, /*include_turns*/ false)
            .await
            .expect_err("deleted thread");
        assert!(format!("{error:#}").contains(&format!("thread not loaded: {id}")));
    }
    server.shutdown().await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reselecting_a_rebound_side_chat_restores_evicted_history() -> Result<()> {
    use crate::app_server_session::ResumeModelSettings;

    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(/*owned*/ true)?;
    let (mut server, model, parent) = Box::pin(saved_chat_parent(&mut app, &tui)).await?;
    app.bind_test_backend(server.backend_id());
    let started = server
        .resume_thread(
            &app.local_settings,
            app.config.clone(),
            parent,
            ResumeModelSettings::PreserveExistingThread,
        )
        .await?;
    app.enqueue_primary_thread_session(started.session, started.turns)
        .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    enable_side_retention(&mut app)?;
    let child = fork_saved_chat(&app, &mut server, parent).await?;
    app.threads.side_threads.insert(
        child,
        SideThreadState {
            storage: SideChatStorage::Attached,
            ..SideThreadState::new(parent)
        },
    );
    app.ensure_thread_channel(child).mark_replay_only();
    app.select_agent_thread(&mut tui, &mut server, child)
        .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    app.chat_widget.insert_str("side draft");
    app.select_agent_thread(&mut tui, &mut server, parent)
        .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;

    // The server retains the completed answer after the final event evicts its delta.
    ask(&mut server, &model, child, "Saved side question").await?;
    app.threads.thread_event_channels[&child]
        .store
        .lock()
        .await
        .capacity = 1;
    for notification in [
        turn_started_notification(child, "turn"),
        agent_message_delta_notification(child, "turn", "reply", "Answer\n"),
        turn_completed_notification(child, "turn", TurnStatus::Completed),
    ] {
        app.enqueue_thread_notification(child, notification).await?;
    }
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    let transcript = |view: &ThreadView| {
        view.transcript_cells
            .iter()
            .flat_map(|cell| cell.raw_lines())
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(
        app.threads.thread_event_channels[&child]
            .store
            .lock()
            .await
            .buffer_truncated
    );
    assert!(transcript(app.view_for_thread(child).unwrap()).contains("Answer"));
    app.rotate_event_receiver(&mut events);
    assert!(!app.should_attach_live_thread_for_selection(child));
    assert!(!app.can_select_resident_view(child));

    app.select_agent_thread(&mut tui, &mut server, child)
        .await?;
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    let text = transcript(&app);
    assert_eq!(app.current_displayed_thread_id(), Some(child));
    assert_eq!(app.chat_widget.composer_text_with_pending(), "side draft");
    assert_eq!(text.matches("Answer").count(), 1, "{text}");
    assert!(text.contains("Saved side question"), "{text}");
    assert!(!text.contains("Main-only prompt"), "{text}");
    server.shutdown().await?;
    Ok(())
}
