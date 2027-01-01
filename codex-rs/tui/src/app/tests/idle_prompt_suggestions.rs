// [ag] Verify that reopened, forked, and side chats display a prompt suggestion before their first local message.
use super::*;
use crate::app_server_session::ResumeModelSettings;
use crate::app_server_session::SideChatStorage;
use codex_app_server_client::AppServerEvent;
use codex_app_server_client::CloudCommand;
use codex_app_server_client::CloudOperation;
use codex_app_server_protocol::ClientRequest;
use core_test_support::responses;
use pretty_assertions::assert_eq;

#[derive(Clone, Copy, PartialEq)]
enum Opening {
    Resume,
    Fork,
    Side(SideChatStorage),
    FullscreenSide,
}

#[test]
fn ag_resume_shows_a_suggestion_after_mcp_startup() -> Result<()> {
    crate::app::test_support::run_suggestion_test(move || check_opening(Opening::Resume))
}

#[tokio::test(start_paused = true)]
async fn ag_resume_requests_the_latest_suggestion_before_drawing() -> Result<()> {
    let (mut server, mut requests) = suggestion_server();
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.bind_test_backend(server.backend_id());
    app.local_settings.tui.suggestions.automatic = Some(true);
    app.chat_widget.local_settings.tui.suggestions.automatic = Some(true);
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let id = ThreadId::new();
    let session = test_thread_session(id, app.config.cwd.to_path_buf());
    app.enqueue_primary_thread_session(
        session,
        vec![
            test_turn("older", TurnStatus::Completed, vec![]),
            test_turn("latest", TurnStatus::Completed, vec![]),
        ],
    )
    .await?;
    app.chat_widget.insert_str("draft");
    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    assert!(app.chat_widget.has_prompt_suggestion());
    let command = tokio::time::timeout(Duration::from_secs(5), requests.recv())
        .await?
        .expect("resume request");
    let CloudOperation::Request(request) = command.operation else {
        panic!("expected request");
    };
    let ClientRequest::ThreadSample { params, .. } = *request else {
        panic!("expected a saved chat sample");
    };
    assert_eq!(params.expected_turn_id, "latest");
    assert_eq!(params.thread_id, id.to_string());
    assert_eq!(app.chat_widget.composer_draft_snapshot().text, "draft");
    assert!(!render_bottom_popup(&app.chat_widget, 80).contains("Generating suggestion…"));
    assert!(requests.try_recv().is_err());
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_suggest_samples_running_and_interrupted_turns_with_automatic_suggestions_off()
-> color_eyre::Result<()> {
    for (status, command) in [
        (TurnStatus::InProgress, "/suggest check the result"),
        (TurnStatus::Interrupted, "/suggest"),
    ] {
        let (mut server, mut commands) = suggestion_server();
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        app.bind_test_backend(server.backend_id());
        app.local_settings.tui.suggestions.automatic = Some(false);
        app.chat_widget.local_settings.tui.suggestions.automatic = Some(false);
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let id = ThreadId::new();
        let session = test_thread_session(id, app.config.cwd.to_path_buf());
        app.enqueue_primary_thread_session(session, vec![test_turn("current", status, vec![])])
            .await?;
        app.chat_widget.insert_str(command);
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        let sample = tokio::time::timeout(Duration::from_secs(5), commands.recv())
            .await?
            .expect("manual sample");
        let CloudOperation::Request(request) = sample.operation else {
            panic!("expected request")
        };
        let ClientRequest::ThreadSample { params, .. } = *request else {
            panic!("expected thread/sample")
        };
        assert_eq!(params.thread_id, id.to_string());
        assert_eq!(params.expected_turn_id, "current");
        assert!(params.allow_in_progress_turn);
        assert_eq!(
            params.prompt.contains("check the result"),
            command.contains("check the result")
        );
        let text = "Check the last result";
        sample
            .response
            .send(Ok(Ok(serde_json::json!({
                "sourceTurnId":"current", "responseId":"response", "text":text
            }))))
            .expect("sample response");
        loop {
            let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
                .await?
                .expect("manual completion");
            let done = matches!(event, AppEvent::PromptSuggestionFinished { .. });
            app.handle_event(&mut tui, &mut server, event).await?;
            if done {
                break;
            }
        }
        assert_eq!(app.chat_widget.composer_draft_snapshot().text, text);
        assert!(commands.try_recv().is_err());
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_interrupt_suppresses_automatic_suggestions_across_redraw_and_reconnect() -> Result<()> {
    let (mut server, mut requests) = suggestion_server();
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.bind_test_backend(server.backend_id());
    app.local_settings.tui.suggestions.automatic = Some(true);
    app.chat_widget.local_settings.tui.suggestions.automatic = Some(true);
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let id = ThreadId::new();
    let session = test_thread_session(id, app.config.cwd.to_path_buf());
    app.enqueue_primary_thread_session(session, vec![]).await?;
    app.enqueue_thread_notification(id, turn_started_notification(id, "stopped"))
        .await?;
    app.enqueue_thread_notification(
        id,
        ServerNotification::TurnCompleted(TurnCompletedNotification {
            thread_id: id.to_string(),
            turn: test_turn("stopped", TurnStatus::Interrupted, vec![]),
        }),
    )
    .await?;
    app.drain_active_thread_events(&mut tui).await?;
    for reconnect in [false, true] {
        if reconnect {
            app.handle_app_server_event(
                &server,
                AppServerEvent::ThreadStreamReconnected(id.to_string()),
            )
            .await;
        }
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        assert!(!app.chat_widget.has_prompt_suggestion());
        assert!(requests.try_recv().is_err());
    }
    Ok(())
}

#[test]
fn ag_fork_shows_a_suggestion_from_inherited_history() -> Result<()> {
    crate::app::test_support::run_suggestion_test(move || check_opening(Opening::Fork))
}

#[test]
fn ag_saved_side_chat_shows_a_suggestion_before_its_first_turn() -> Result<()> {
    crate::app::test_support::run_suggestion_test(move || {
        check_opening(Opening::Side(SideChatStorage::Attached))
    })
}

#[test]
fn ag_fresh_side_chat_shows_progress_during_mcp_startup() -> Result<()> {
    crate::app::test_support::run_suggestion_test(move || check_opening(Opening::FullscreenSide))
}

#[test]
fn ag_temporary_side_chat_shows_a_suggestion_before_its_first_turn() -> Result<()> {
    crate::app::test_support::run_suggestion_test(move || {
        check_opening(Opening::Side(SideChatStorage::Temporary))
    })
}

fn suggestion_server() -> (AppServerSession, UnboundedReceiver<CloudCommand>) {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;

    let (client, mut commands, _server_events) = CloudClient::channel(8);
    let (suggestions, requests) = tokio::sync::mpsc::unbounded_channel();
    // Drawing a conversation also sends unrelated requests, including read receipts.
    tokio::spawn(async move {
        while let Some(command) = commands.recv().await {
            if let CloudOperation::Request(request) = &command.operation {
                match request.as_ref() {
                    ClientRequest::ThreadSample { .. } | ClientRequest::ThreadFork { .. } => {
                        suggestions.send(command).expect("suggestion receiver");
                        continue;
                    }
                    ClientRequest::ConfigRead { .. } => {
                        let config = serde_json::json!({"config": {}, "origins": {}});
                        let _ = command.response.send(Ok(Ok(config)));
                        continue;
                    }
                    _ => {}
                }
            }
            let _ = command.response.send(Ok(Ok(serde_json::json!({}))));
        }
    });
    let server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::app_server_session::ThreadParamsMode::Cloud,
    );
    (server, requests)
}

#[tokio::test]
async fn ag_background_main_and_saved_side_request_suggestions_before_selection() -> Result<()> {
    check_background_replies(SideChatStorage::Attached).await
}

#[tokio::test]
async fn ag_background_fork_and_temporary_side_request_suggestions_before_selection() -> Result<()>
{
    check_background_replies(SideChatStorage::Temporary).await
}

async fn check_background_replies(storage: SideChatStorage) -> Result<()> {
    let (mut server, mut requests) = suggestion_server();
    let (mut app, mut tui, mut events) = make_routed_test_app().await?;
    app.bind_test_backend(server.backend_id());
    app.backend_registry.connect(&server);
    enable_side_retention(&mut app)?;
    tui.set_owned_screen(true)?;
    app.local_settings.tui.suggestions.automatic = Some(true);
    let parent = ThreadId::new();
    let child = ThreadId::new();
    let cwd = app.config.cwd.to_path_buf();
    let mut primary = test_thread_session(parent, cwd.clone());
    if storage == SideChatStorage::Temporary {
        primary.forked_from_id = Some(ThreadId::new());
    }
    app.enqueue_primary_thread_session(primary, Vec::new())
        .await?;
    let mut side = SideThreadState::new(parent);
    side.storage = storage;
    app.threads.side_threads.insert(child, side);
    let mut session = test_thread_session(child, cwd);
    session.model = "side-model".into();
    app.threads.thread_event_channels.insert(
        child,
        ThreadEventChannel::new_with_session(THREAD_EVENT_CHANNEL_CAPACITY, session, Vec::new()),
    );
    for (id, turn) in [(parent, "parent-turn"), (child, "side-turn")] {
        Box::pin(app.select_agent_thread(&mut tui, &mut server, id)).await?;
        app.enqueue_thread_notification(id, turn_started_notification(id, turn))
            .await?;
        app.drain_active_thread_events(&mut tui).await?;
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
    }

    // Keep the first request pending until the other chat also requests a suggestion.
    let mut pending = Vec::new();
    for (id, turn, suggestion) in [
        (parent, "parent-turn", "Check the main fix"),
        (child, "side-turn", "Check the side fix"),
    ] {
        assert_ne!(app.active_thread_id(), Some(id));
        let answer = ThreadItemPayload::AgentMessage {
            file_environment: None,
            id: "reply".into(),
            text: "Fixed the timeout.".into(),
            phase: None,
            moderation: None,
            delivery: None,
            questions: None,
            intelligent_ui: None,
            memory_citation: None,
        };
        app.enqueue_thread_notification(
            id,
            ServerNotification::TurnCompleted(TurnCompletedNotification {
                thread_id: id.to_string(),
                turn: test_turn(turn, TurnStatus::Completed, vec![answer]),
            }),
        )
        .await?;
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        let command = tokio::time::timeout(Duration::from_secs(5), requests.recv())
            .await?
            .expect("background request");
        let CloudOperation::Request(request) = command.operation else {
            panic!("expected a suggestion request");
        };
        if id == child && storage == SideChatStorage::Temporary {
            let ClientRequest::ThreadFork { params, .. } = *request else {
                panic!("expected an isolated fork for the temporary chat");
            };
            assert_eq!(params.thread_id, child.to_string());
            assert_eq!(params.model.as_deref(), Some("side-model"));
            assert!(params.ephemeral);
            break;
        }
        let ClientRequest::ThreadSample { params, .. } = *request else {
            panic!("expected a saved chat sample");
        };
        assert_eq!(params.thread_id, id.to_string());
        assert_eq!(params.expected_turn_id, turn);
        pending.push((id, turn, suggestion, command.response));
        if id == parent {
            Box::pin(app.select_agent_thread(&mut tui, &mut server, parent)).await?;
            boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
            drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
            assert!(render_bottom_popup(&app.chat_widget, 80).contains("Generating suggestion…"));
        }
    }
    for (id, turn, suggestion, response) in pending.into_iter().rev() {
        response
            .send(Ok(Ok(serde_json::json!({
                "sourceTurnId": turn, "responseId": "response", "text": suggestion
            }))))
            .expect("sample response");
        loop {
            let event = events.recv().await.expect("sample completion");
            let done = matches!(&event, AppEvent::PromptSuggestionFinished { request, .. } if request.thread_id == id);
            boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
            if done {
                break;
            }
        }
        if id == child {
            assert!(render_bottom_popup(&app.chat_widget, 80).contains("Generating suggestion…"));
        }
    }
    assert!(render_bottom_popup(&app.chat_widget, 80).contains("Check the main fix"));
    if storage == SideChatStorage::Attached {
        Box::pin(app.select_agent_thread(&mut tui, &mut server, child)).await?;
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        assert!(render_bottom_popup(&app.chat_widget, 80).contains("Check the side fix"));
    }
    assert!(requests.try_recv().is_err(), "duplicate suggestion request");
    Ok(())
}

#[tokio::test]
async fn ag_reuse_suggestions_across_side_chats_until_the_next_turn() -> Result<()> {
    let (mut server, mut requests) = suggestion_server();
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.bind_test_backend(server.backend_id());
    app.config.features.enable(Feature::TuiWorkspace)?;
    app.local_settings.transcript_mode = crate::transcript_mode::TranscriptMode::Owned;
    app.local_settings.tui.suggestions.automatic = Some(true);
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    let parent = ThreadId::new();
    let first = ThreadId::new();
    let second = ThreadId::new();
    let turns = || vec![test_turn("turn-1", TurnStatus::Completed, vec![])];
    let cwd = app.config.cwd.to_path_buf();
    app.enqueue_primary_thread_session(test_thread_session(parent, cwd.clone()), turns())
        .await?;
    for id in [first, second] {
        app.threads.thread_event_channels.insert(
            id,
            ThreadEventChannel::new_with_session(
                THREAD_EVENT_CHANNEL_CAPACITY,
                test_thread_session(id, cwd.clone()),
                turns(),
            ),
        );
        let mut side = SideThreadState::new(parent);
        side.storage = SideChatStorage::Attached;
        app.threads.side_threads.insert(id, side);
    }
    for (id, expected, generate) in [
        (parent, "Main suggestion", true),
        (first, "First suggestion", true),
        (second, "Second suggestion", true),
        (first, "First suggestion", false),
        (parent, "Main suggestion", false),
        (second, "Second suggestion", false),
        (first, "", false),
        (first, "New suggestion", true),
    ] {
        if expected == "New suggestion" {
            let channel = &app.threads.thread_event_channels[&id];
            channel.store.lock().await.set_turns(vec![test_turn(
                "turn-2",
                TurnStatus::Completed,
                vec![],
            )]);
            app.chat_widget.clear_prompt_suggestion();
        }
        Box::pin(app.select_agent_thread(&mut tui, &mut server, id)).await?;
        assert_eq!(app.active_thread_id(), Some(id));
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        if generate {
            let pending = render_bottom_popup(&app.chat_widget, 80);
            assert!(pending.contains("Generating suggestion…"), "{pending}");
            let command = requests.recv().await.expect("sample request");
            let CloudOperation::Request(request) = command.operation else {
                panic!("expected a request");
            };
            let ClientRequest::ThreadSample { params, .. } = *request else {
                panic!("expected a sample");
            };
            let response = command.response;
            assert_eq!(params.thread_id, id.to_string());
            if id == parent {
                // Clear the draft while the original sample is still waiting for its reply.
                for code in [KeyCode::Char('x'), KeyCode::Backspace] {
                    boxed_future!(app.handle_tui_event(
                        &mut tui,
                        &mut server,
                        TuiEvent::Key(code.into())
                    ))
                    .await?;
                    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw))
                        .await?;
                    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
                }
                assert!(
                    render_bottom_popup(&app.chat_widget, 80).contains("Generating suggestion…")
                );
            }
            let background = id != parent && params.expected_turn_id == "turn-1";
            if background {
                // Revisit the pending request, then let it finish while the parent has focus.
                for target in [parent, id, parent] {
                    Box::pin(app.select_agent_thread(&mut tui, &mut server, target)).await?;
                    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
                    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw))
                        .await?;
                    drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
                    let composer = render_bottom_popup(&app.chat_widget, 80);
                    let label = if target == parent {
                        "Main suggestion"
                    } else {
                        "Generating suggestion…"
                    };
                    assert!(composer.contains(label), "{composer}");
                }
            }
            assert!(!response.is_closed(), "the original sample was canceled");
            assert!(
                requests.try_recv().is_err(),
                "the composer requested a second sample"
            );
            response.send(Ok(Ok(serde_json::json!({
                "sourceTurnId": params.expected_turn_id, "responseId": "response", "text": expected
            })))).expect("sample response");
            loop {
                let event = events.recv().await.expect("sample completion");
                let done = matches!(event, AppEvent::PromptSuggestionFinished { .. });
                boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
                if done {
                    break;
                }
            }
            if background {
                assert!(render_bottom_popup(&app.chat_widget, 80).contains("Main suggestion"));
                Box::pin(app.select_agent_thread(&mut tui, &mut server, id)).await?;
                drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
                boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
                drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
            }
        }
        let composer = render_bottom_popup(&app.chat_widget, 80);
        assert!(!composer.contains("Generating suggestion…"), "{composer}");
        if expected.is_empty() {
            assert!(!composer.contains("First suggestion"), "{composer}");
        } else {
            assert!(composer.contains(expected), "{composer}");
        }
        if id == first && !generate && !expected.is_empty() {
            boxed_future!(app.handle_tui_event(
                &mut tui,
                &mut server,
                TuiEvent::Key(KeyCode::Esc.into())
            ))
            .await?;
            drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        }
        assert!(requests.try_recv().is_err(), "unexpected extra sample");
    }
    Ok(())
}

async fn check_opening(opening: Opening) -> Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let model = responses::start_mock_server().await;
    let config = app_test_support::MockResponsesConfig::new(&model.uri());
    let config = if opening == Opening::Side(SideChatStorage::Temporary) {
        config.disable_feature(Feature::TuiWorkspace)
    } else {
        config.enable_feature(Feature::TuiWorkspace)
    };
    config.write(&app.config.codex_home)?;
    app.config = app
        .rebuild_config_for_cwd(app.config.cwd.to_path_buf())
        .await?;
    app.local_settings.transcript_mode = crate::transcript_mode::TranscriptMode::Terminal;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    if opening == Opening::FullscreenSide {
        enable_side_retention(&mut app)?;
        tui.set_owned_screen(true)?;
    }
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let started = server.start_thread(&app.config).await?;
    let parent = started.session.thread_id;
    side_chat_policy_tests::ask(&mut server, &model, parent, "Investigate service latency").await?;
    server
        .thread_set_name(parent, "Service latency".into())
        .await?;

    let started = match opening {
        Opening::Resume => {
            server
                .resume_thread(
                    &app.local_settings,
                    app.config.clone(),
                    parent,
                    ResumeModelSettings::PreserveExistingThread,
                )
                .await?
        }
        Opening::Fork => {
            let mut fork = server
                .fork_thread(&app.local_settings, app.config.clone(), parent)
                .await?;
            // The server has the parent context even before the TUI loads the first page.
            fork.turns.clear();
            fork
        }
        Opening::Side(_) | Opening::FullscreenSide => started,
    };
    app.enqueue_primary_thread_session(started.session, started.turns)
        .await?;
    if matches!(opening, Opening::Side(_) | Opening::FullscreenSide) {
        // Exercise the new side view without sampling the parent during its own replay.
        app.chat_widget.local_settings.tui.suggestions.automatic = Some(false);
        Box::pin(app.handle_start_side(
            &mut tui,
            &mut server,
            parent,
            None,
            crate::app_event::SideStartMode::New,
        ))
        .await?;
        while app.side_thread_for_parent(parent).is_none() {
            let event = events.recv().await.expect("side creation");
            boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
        }
        let child = app.side_thread_for_parent(parent).expect("new side chat");
        assert_eq!(app.active_thread_id(), Some(child));
        assert!(
            app.chat_widget.has_prompt_suggestion(),
            "side chat waited for a redraw"
        );
        if let Opening::Side(storage) = opening {
            assert_eq!(app.threads.side_threads[&child].storage, storage);
        }
    }

    let response = responses::mount_sse_once(
        &model,
        responses::sse(vec![
            responses::ev_response_created("suggestion"),
            responses::ev_assistant_message(
                "reply",
                if opening == Opening::Resume {
                    "Check the slowest request"
                } else {
                    r#"{"suggestion":"Check the slowest request"}"#
                },
            ),
            responses::ev_completed("suggestion"),
        ]),
    )
    .await;
    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
    assert!(
        app.chat_widget.has_prompt_suggestion(),
        "idle composer did not request a suggestion"
    );

    let active = app.active_thread_id().expect("active conversation");
    let mcp = |status| {
        ServerNotification::McpServerStatusUpdated(McpServerStatusUpdatedNotification {
            thread_id: Some(active.to_string()),
            environment_id: None,
            name: "tools".to_owned(),
            status,
            duration_ms: None,
            error: None,
            failure_reason: None,
        })
    };
    let starting_tools = matches!(opening, Opening::Resume | Opening::FullscreenSide);
    if starting_tools {
        app.chat_widget
            .handle_server_notification(mcp(McpServerStartupState::Starting), None);
        assert!(
            app.chat_widget.has_prompt_suggestion(),
            "MCP startup canceled the suggestion"
        );
    }

    let mut cancellation = tokio_util::sync::CancellationToken::new();
    loop {
        tokio::select! {
            _ = cancellation.cancelled() => panic!("Codex canceled the suggestion"),
            Some(event) = events.recv() => {
                let generating = matches!(event, AppEvent::GeneratePromptSuggestion(_));
                if let AppEvent::GeneratePromptSuggestion(request) = &event {
                    cancellation = request.cancellation.clone();
                }
                let finished = matches!(event, AppEvent::PromptSuggestionFinished { .. });
                boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
                if generating && opening == Opening::FullscreenSide {
                    boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
                    let screen = buffer_text(tui.terminal.previous_buffer());
                    assert!(screen.contains("Generating suggestion…"), "{screen}");
                }
                if finished {
                    break;
                }
            }
            Some(event) = server.next_event() => {
                app.handle_backend_event(&server, event).await;
                app.drain_active_thread_events(&mut tui).await?;
            }
        }
        assert!(
            app.chat_widget.has_prompt_suggestion(),
            "suggestion canceled during generation"
        );
    }
    if starting_tools {
        let composer = render_bottom_popup(&app.chat_widget, 80);
        assert!(composer.contains("Check the slowest request"), "{composer}");
        app.chat_widget
            .handle_server_notification(mcp(McpServerStartupState::Ready), None);
    }
    assert!(
        response.single_request().body_json()["input"]
            .to_string()
            .contains("Investigate service latency")
    );
    assert!(app.chat_widget.composer_is_empty());
    let composer = render_bottom_popup(&app.chat_widget, 80);
    assert!(composer.contains("Check the slowest request"), "{composer}");
    assert!(
        !composer.contains("Generating suggestion…") && !composer.contains("{\"suggestion\""),
        "{composer}"
    );
    // [ag] Replacing the composer must reuse both sampled and inherited suggestions.
    app.chat_widget.clear_prompt_suggestion();
    for _ in 0..2 {
        boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        assert!(!render_bottom_popup(&app.chat_widget, 80).contains("Generating suggestion…"));
        drain_app_events(&mut app, &mut tui, &mut server, &mut events).await?;
        let composer = render_bottom_popup(&app.chat_widget, 80);
        assert!(composer.contains("Check the slowest request"), "{composer}");
    }
    server.shutdown().await?;
    if opening == Opening::Resume {
        let (mut fresh, mut events, _ops) = make_test_app_with_channels().await;
        fresh.config = app.config.clone();
        fresh.local_settings = app.local_settings.clone();
        let mut server =
            Box::pin(crate::start_embedded_app_server_for_picker(&fresh.config)).await?;
        fresh.bind_test_backend(server.backend_id());
        let resumed = server
            .resume_thread(
                &fresh.local_settings,
                fresh.config.clone(),
                parent,
                ResumeModelSettings::PreserveExistingThread,
            )
            .await?;
        fresh
            .enqueue_primary_thread_session(resumed.session, resumed.turns)
            .await?;
        boxed_future!(fresh.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        drain_app_events(&mut fresh, &mut tui, &mut server, &mut events).await?;
        let composer = render_bottom_popup(&fresh.chat_widget, 80);
        assert!(composer.contains("Check the slowest request"), "{composer}");
        boxed_future!(fresh.handle_tui_event(
            &mut tui,
            &mut server,
            TuiEvent::Key(KeyCode::Esc.into())
        ))
        .await?;
        drain_app_events(&mut fresh, &mut tui, &mut server, &mut events).await?;
        fresh.threads.fork.suggestions.clear();
        fresh.chat_widget.clear_prompt_suggestion();
        boxed_future!(fresh.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw)).await?;
        drain_app_events(&mut fresh, &mut tui, &mut server, &mut events).await?;
        assert!(!fresh.chat_widget.has_prompt_suggestion());
        server.shutdown().await?;
    }
    assert_eq!(response.requests().len(), 1);
    Ok(())
}
