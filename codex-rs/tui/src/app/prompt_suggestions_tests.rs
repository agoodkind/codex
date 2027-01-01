// [ag] Check prompt suggestions for idle conversations and side chats.
//! Exercise sampling and isolated forks through the app-server API.

use super::*;
use crate::app::session_lifecycle::ThreadAttachPresentation;
use crate::app::test_support::make_test_app;
use crate::app_event_sender::AppEventSender;
use crate::slash_command::SlashCommand;
use crate::test_support::PathBufExt;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use codex_app_server_protocol::UserInput;
use codex_model_provider_info::ModelProviderInfo;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use tempfile::tempdir;
use tokio::sync::mpsc::unbounded_channel;

#[tokio::test(start_paused = true)]
async fn ag_rename_during_a_turn_only_saves_the_latest_request_on_the_original_thread()
-> color_eyre::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;
    use crate::app::tests::test_turn;
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_client::CloudOperation;

    let (client, mut commands, _events) = CloudClient::channel(8);
    let mut server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::app_server_session::ThreadParamsMode::Cloud,
    );
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.bind_test_backend(server.backend_id());
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let id = ThreadId::new();
    let session = test_thread_session(id, app.config.cwd.to_path_buf());
    app.enqueue_primary_thread_session(
        session,
        vec![
            test_turn("interrupted-snapshot", TurnStatus::InProgress, vec![]),
            test_turn("last-completed", TurnStatus::Completed, vec![]),
        ],
    )
    .await?;
    app.chat_widget.local_settings.tui.chat_titles.model = Some("missing-model".into());
    app.suggest_thread_name(&mut server, id, uuid::Uuid::new_v4())
        .await;
    let failed = commands.recv().await.expect("title request");
    let CloudOperation::Request(request) = failed.operation else {
        panic!("expected request")
    };
    let ClientRequest::ThreadSample { params, .. } = *request else {
        panic!("expected sample")
    };
    assert_eq!(params.model.as_deref(), Some("missing-model"));
    assert_eq!(params.expected_turn_id, "last-completed");
    failed
        .response
        .send(Err(std::io::Error::other("model unavailable")))
        .unwrap();
    loop {
        let event = events.recv().await.expect("failed title");
        if let AppEvent::GeneratedThreadTitle { ref result, .. } = event {
            assert!(result.is_err());
            app.handle_event(&mut tui, &mut server, event).await?;
            break;
        }
    }
    assert!(commands.try_recv().is_err());
    app.chat_widget.local_settings.tui.chat_titles.model = None;
    app.ensure_thread_channel(id)
        .store
        .lock()
        .await
        .set_active_turn_id("current".into());
    let mut replies = Vec::new();
    for title in ["stale-generated-title", "fix-daemon-updates"] {
        app.suggest_thread_name(&mut server, id, uuid::Uuid::new_v4())
            .await;
        let sample = commands.recv().await.expect("sample");
        let CloudOperation::Request(request) = sample.operation else {
            panic!("expected request")
        };
        let ClientRequest::ThreadSample { params, .. } = *request else {
            panic!("expected sample")
        };
        assert_eq!(params.thread_id, id.to_string());
        assert_eq!(params.expected_turn_id, "current");
        assert_eq!(params.model, None);
        assert!(params.allow_in_progress_turn);
        assert_eq!(params.effort, Some(ReasoningEffortConfig::Low));
        let text = json!({"title":title}).to_string();
        sample
            .response
            .send(Ok(Ok(
                json!({"sourceTurnId":"current","responseId":"response","text":text}),
            )))
            .expect("sample response");
        loop {
            let event = events.recv().await.expect("title completion");
            if matches!(event, AppEvent::GeneratedThreadTitle { .. }) {
                replies.push(event);
                break;
            }
        }
    }
    let other = ThreadId::new();
    app.bind_thread_view(Some(other));
    app.configure_test_thread(other);
    for event in replies {
        app.handle_event(&mut tui, &mut server, event).await?;
    }
    let write = commands.recv().await.expect("save title");
    let CloudOperation::Request(request) = write.operation else {
        panic!("expected request")
    };
    let ClientRequest::ThreadSetName { params, .. } = *request else {
        panic!("expected title write")
    };
    assert_eq!(params.thread_id, id.to_string());
    assert_eq!(params.name, "fix-daemon-updates");
    assert_ne!(
        app.chat_widget.thread_name().as_deref(),
        Some("fix-daemon-updates")
    );
    write.response.send(Ok(Ok(json!({})))).expect("title saved");
    assert!(app.threads.pending_thread_titles.is_empty());
    Ok(())
}

#[tokio::test]
async fn ag_idle_prompt_suggests_once_for_the_latest_turn() -> color_eyre::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;
    use crate::app::tests::test_turn;

    let (client, _commands, _events) = codex_app_server_client::CloudClient::channel(8);
    let mut server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        codex_app_server_client::AppServerClient::Cloud(client),
        crate::app_server_session::ThreadParamsMode::Cloud,
    );
    for (status, draft, expected) in [
        (TurnStatus::Completed, "", vec!["latest"]),
        (TurnStatus::Interrupted, "", vec![]),
        (TurnStatus::Failed, "", vec!["latest"]),
        (TurnStatus::InProgress, "", vec![]),
        (TurnStatus::Completed, "draft", vec!["latest"]),
    ] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        app.chat_widget.local_settings.tui.suggestions.automatic = Some(true);
        let id = ThreadId::new();
        let answer = |turn_id: &str, status| {
            test_turn(
                turn_id,
                status,
                vec![ThreadItemPayload::AgentMessage {
                    file_environment: None,
                    id: format!("answer-{turn_id}"),
                    text: "Done".into(),
                    phase: None,
                    moderation: None,
                    delivery: None,
                    questions: None,
                    intelligent_ui: None,
                    memory_citation: None,
                }],
            )
        };
        let mut session = test_thread_session(id, app.config.cwd.to_path_buf());
        session.forked_from_id = Some(ThreadId::new());
        app.enqueue_primary_thread_session(
            session,
            vec![
                answer("older", TurnStatus::Completed),
                answer("latest", status),
            ],
        )
        .await?;
        if !draft.is_empty() {
            app.chat_widget.insert_str(draft);
        }
        let mut tui = crate::tui::test_support::make_test_tui()?;
        for _ in 0..2 {
            crate::boxed_future!(app.handle_tui_event(&mut tui, &mut server, TuiEvent::Draw))
                .await?;
        }
        let mut requests = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let AppEvent::GeneratePromptSuggestion(request) = event {
                requests.push(request.turn_id.expect("saved turn ID"));
            }
        }
        assert_eq!(requests, expected);
        assert_eq!(app.chat_widget.composer_draft_snapshot().text, draft);
    }
    Ok(())
}

#[tokio::test]
async fn ag_manual_requests_supersede_each_other_without_replacing_the_cached_suggestion()
-> color_eyre::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;
    use crate::app::tests::test_turn;
    use crate::chatwidget::tests::helpers::render_bottom_popup;

    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let backend = crate::backend_id::BackendId::new();
    app.bind_test_backend(backend);
    app.local_settings.tui.suggestions.automatic = Some(true);
    app.chat_widget.local_settings.tui.suggestions.automatic = Some(true);
    let id = ThreadId::new();
    let session = test_thread_session(id, app.config.cwd.to_path_buf());
    app.enqueue_primary_thread_session(
        session,
        vec![test_turn("turn", TurnStatus::Completed, vec![])],
    )
    .await?;
    let mut next_request = || {
        std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::GeneratePromptSuggestion(request) => Some(request),
                _ => None,
            })
            .expect("suggestion request")
    };
    app.suggest_when_idle(id).await;
    let original = next_request();
    assert!(
        app.begin_suggestion(backend, &original, true, None)
            .await
            .is_some()
    );
    app.finish_prompt_suggestion(backend, &original, Some("Original".into()))
        .await;

    app.chat_widget.request_manual_suggestion(Some("add tests"));
    let mut first = next_request();
    first.turn_id.clone_from(&original.turn_id);
    assert!(
        app.begin_suggestion(backend, &first, true, None)
            .await
            .is_some()
    );
    app.chat_widget.dispatch_command(SlashCommand::Suggest);
    let mut second = next_request();
    assert!(first.cancellation.is_cancelled());
    assert_eq!(second.guidance, None);
    second.turn_id.clone_from(&original.turn_id);
    assert!(
        app.begin_suggestion(backend, &second, true, None)
            .await
            .is_some()
    );
    app.finish_prompt_suggestion(backend, &first, Some("Stale".into()))
        .await;
    assert!(app.chat_widget.composer_draft_snapshot().text.is_empty());
    app.finish_prompt_suggestion(backend, &second, Some("X".into()))
        .await;
    assert_eq!(app.chat_widget.composer_draft_snapshot().text, "X");
    app.chat_widget
        .handle_key_event(crossterm::event::KeyCode::Backspace.into());
    assert!(render_bottom_popup(&app.chat_widget, 80).contains("Original"));

    app.chat_widget.clear_prompt_suggestion();
    app.suggest_when_idle(id).await;
    let restored = next_request();
    assert_eq!(restored.guidance, None);
    assert!(
        app.begin_suggestion(backend, &restored, true, None)
            .await
            .is_none()
    );
    app.dismiss_prompt_suggestion(backend, &original).await;
    app.chat_widget.clear_prompt_suggestion();
    app.suggest_when_idle(id).await;
    let latest = next_request();
    assert!(
        app.begin_suggestion(backend, &latest, true, None)
            .await
            .is_none()
    );
    assert!(render_bottom_popup(&app.chat_widget, 80).contains("Original"));

    app.chat_widget.apply_external_edit("private draft".into());
    app.chat_widget
        .handle_key_event(crossterm::event::KeyEvent::new(
            crossterm::event::KeyCode::Char('s'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
    app.suggest_when_idle(id).await;
    let fresh = next_request();
    assert_eq!(fresh.guidance, None);
    assert!(
        app.begin_suggestion(backend, &fresh, true, None)
            .await
            .is_some()
    );
    app.finish_prompt_suggestion(backend, &fresh, Some("Fresh suggestion".into()))
        .await;
    let rendered = render_bottom_popup(&app.chat_widget, 80);
    assert!(rendered.contains("1 message stashed"));
    assert!(rendered.contains("Fresh suggestion"));
    assert!(!rendered.contains("Original"));
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_prompt_sample_cancels_only_the_pending_request() {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_client::CloudOperation;
    use tokio_util::sync::CancellationToken;

    for (timeout, manual) in [(false, false), (false, true), (true, true)] {
        let (client, mut commands, _events) = CloudClient::channel(2);
        let handle = AppServerClient::Cloud(client).request_handle();
        let request = SuggestionRequest {
            manual,
            guidance: None,
            empty_history: false,
            keys: Default::default(),
            thread_id: ThreadId::new(),
            turn_id: Some("latest".into()),
            summary: None,
            id: uuid::Uuid::new_v4(),
            generating: Default::default(),
            cancellation: CancellationToken::new(),
        };
        let cancellation = request.cancellation.clone();
        let thread = request.thread_id;
        let task = tokio::spawn(async move {
            sample_suggestion(
                &handle,
                &request,
                "latest",
                Sample::Suggestion,
                None,
                None,
                Default::default(),
            )
            .await
        });
        let pending = commands.recv().await.expect("sample request");
        let CloudOperation::Request(sample) = pending.operation else {
            panic!("expected a sample request");
        };
        let ClientRequest::ThreadSample { request_id, params } = *sample else {
            panic!("expected thread/sample");
        };
        assert_eq!(params.thread_id, thread.to_string());
        assert_eq!(params.expected_turn_id, "latest");
        assert_eq!(params.allow_in_progress_turn, manual);
        assert_eq!(params.output_schema, None);
        assert_eq!(params.effort, Some(ReasoningEffortConfig::Low));
        assert_eq!(params.model, None);
        if timeout {
            tokio::time::advance(SUGGESTION_TIMEOUT).await;
        } else {
            cancellation.cancel();
        }
        assert_eq!(task.await.expect("sample task"), None);
        assert_eq!(cancellation.is_cancelled(), !timeout);
        let cancel = commands.recv().await.expect("cancel request");
        let CloudOperation::Request(operation) = cancel.operation else {
            panic!("expected a cancel request");
        };
        assert!(
            matches!(*operation, ClientRequest::ThreadSampleCancel { params, .. }
                if params.request_id == request_id)
        );
        cancel
            .response
            .send(Ok(Ok(json!({}))))
            .expect("cancel response");
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Scenario {
    Rename,
    Blank,
    Success,
    SavedSide,
    TemporarySide,
    TemporaryLow,
    Timeout,
}

#[tokio::test]
async fn ag_suggest_in_a_blank_chat_inserts_a_draft_without_submitting() -> color_eyre::Result<()> {
    check_suggestion(Scenario::Blank).await
}

#[tokio::test]
async fn ag_prompt_suggestion_fork_preserves_request_prefix_and_stays_hidden()
-> color_eyre::Result<()> {
    check_suggestion(Scenario::Success).await
}

#[tokio::test]
async fn ag_saved_side_chat_samples_after_a_reply() -> color_eyre::Result<()> {
    check_suggestion(Scenario::SavedSide).await
}

#[tokio::test]
async fn ag_temporary_side_chat_suggests_from_its_model_context() -> color_eyre::Result<()> {
    check_suggestion(Scenario::TemporarySide).await
}

#[tokio::test]
async fn ag_temporary_suggestion_uses_supported_low_effort() -> color_eyre::Result<()> {
    check_suggestion(Scenario::TemporaryLow).await
}

#[tokio::test]
async fn ag_prompt_suggestion_timeout_detaches_the_pending_fork() -> color_eyre::Result<()> {
    check_suggestion(Scenario::Timeout).await
}

#[tokio::test]
async fn ag_rename_samples_and_saves_title() -> color_eyre::Result<()> {
    check_suggestion(Scenario::Rename).await
}

async fn check_suggestion(scenario: Scenario) -> color_eyre::Result<()> {
    crate::boxed_future!(run_suggestion(scenario)).await
}

async fn run_suggestion(scenario: Scenario) -> color_eyre::Result<()> {
    let rename = scenario == Scenario::Rename;
    let blank = scenario == Scenario::Blank;
    let scenario = if rename || blank {
        Scenario::Success
    } else {
        scenario
    };
    let server = wiremock::MockServer::start().await;
    let parent_response = if blank {
        None
    } else {
        Some(
            responses::mount_sse_once(
                &server,
                responses::sse(vec![
                    responses::ev_response_created("parent"),
                    responses::ev_assistant_message("answer", "Fixed the timeout."),
                    responses::ev_completed("parent"),
                ]),
            )
            .await,
        )
    };
    let codex_home = tempdir()?;
    let provider_id = "suggestion-test";
    std::fs::write(
        codex_home.path().join("config.toml"),
        format!(
            "model = \"gpt-5.2\"\n\
             model_provider = \"{provider_id}\"\n\n\
             [agents]\nenabled = true\n\
             [features]\nmulti_agent = true\n\
             [[model_providers]]\nid = 'background'\n\
             name = \"Background\"\n\
             base_url = \"{0}/v1\"\n\
             env_key = \"CARGO_PKG_NAME\"\n\
             discover_models = false\nmodels = [{{id='gpt-5.1'}}, {{id='gpt-5.4'}}]\n\
             [[model_providers]]\nid = '{provider_id}'\n\
             name = \"Suggestion test\"\n\
             base_url = \"{}/v1\"\n\
             wire_api = \"responses\"\n\
             request_max_retries = 0\n\
             stream_max_retries = 0\n",
            server.uri()
        ),
    )?;

    let mut app = make_test_app().await;
    let (event_tx, mut event_rx) = unbounded_channel();
    app.local_settings.tui.animations = false;
    app.local_settings.tui.suggestions.automatic = Some(true);
    app.app_event_tx = AppEventSender::new(event_tx);
    app.config.codex_home = codex_home.path().to_path_buf().abs();
    app.config.sqlite =
        codex_state::SqliteConfig::new_for_testing(codex_home.path().to_path_buf().abs());
    app.config.model = Some("gpt-5.2".to_string());
    app.config.model_provider_id = provider_id.to_string();
    app.config.model_provider = ModelProviderInfo {
        name: "Suggestion test".to_string(),
        base_url: Some(format!("{}/v1", server.uri())),
        request_max_retries: Some(0),
        stream_max_retries: Some(0),
        ..ModelProviderInfo::default()
    };

    let mut tui = crate::tui::test_support::make_test_tui()?;
    let mut app_server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(app_server.backend_id());
    let uses_sample = !blank && matches!(scenario, Scenario::Success | Scenario::SavedSide);
    let storage = if scenario == Scenario::SavedSide {
        SideChatStorage::Attached
    } else {
        SideChatStorage::Temporary
    };
    let started = if scenario != Scenario::Success {
        let parent = app_test_support::create_fake_paginated_rollout(
            codex_home.path(),
            "2025-01-05T12-00-00",
            "2025-01-05T12:00:00Z",
            "Investigate service latency",
            Some(provider_id),
            None,
        )
        .expect("create main conversation");
        let side = app_server
            .sidebar_fork(
                app.local_settings.clone(),
                app.config.clone(),
                None,
                ThreadId::from_string(&parent)?,
                None,
                storage,
            )
            .await?;
        assert_eq!(side.storage, storage);
        side.boundary.expect("inject side chat instructions");
        let mut history = Vec::new();
        for i in 1..=9 {
            history.push(serde_json::from_value(json!({
                "type": "message", "role": "user",
                "content": [{"type": "input_text", "text": format!("Side question {i}")}]
            }))?);
            history.push(serde_json::from_value(json!({
                "type": "message", "role": "assistant",
                "content": [{"type": "output_text", "text": format!("Side answer {i}")}]
            }))?);
        }
        app_server
            .thread_inject_items(side.thread.session.thread_id, history)
            .await?;
        side.thread
    } else {
        app_server.start_thread(&app.config).await?
    };
    let parent = started.session.forked_from_id;
    let thread_id = started.session.thread_id;
    app.replace_chat_widget_with_app_server_thread(
        &mut tui,
        started,
        ThreadAttachPresentation::SessionLineage,
        /*initial_user_message*/ None,
    )
    .await?;

    let override_model = matches!(scenario, Scenario::SavedSide | Scenario::TemporarySide);
    if scenario == Scenario::TemporaryLow {
        let mut preset = crate::test_support::TEST_MODEL_PRESETS
            .iter()
            .find(|preset| {
                preset
                    .supported_reasoning_efforts
                    .iter()
                    .any(|level| level.effort == ReasoningEffortConfig::Low)
            })
            .expect("model with low effort")
            .clone();
        preset.model = "gpt-5.2".into();
        app.chat_widget
            .refresh_retained_model_catalog(std::sync::Arc::new(
                crate::model_catalog::ModelCatalog::new(vec![preset], Some(provider_id.into())),
            ));
    }
    if override_model {
        app.chat_widget
            .local_settings
            .tui
            .feature_models
            .suggestions = Some(codex_config::types::FeatureModel::Fixed(
            codex_config::config_toml::delegation::Target {
                provider: "background".into(),
                model: "gpt-5.1".into(),
            },
        ));
    }
    app.chat_widget.local_settings.tui.chat_titles.model = Some("gpt-5.4".into());
    if scenario != Scenario::Success {
        let mut side = crate::app::side::SideThreadState::new(parent.expect("side chat parent"));
        side.storage = storage;
        app.threads.side_threads.insert(thread_id, side);
        app.chat_widget.set_side_conversation_active(true);
    } else if !blank {
        app_server
            .thread_set_name(thread_id, "Timeout fix".into())
            .await?;
    }
    app.chat_widget
        .on_thread_name_updated(thread_id, Some("Timeout fix".into()));
    while event_rx.try_recv().is_ok() {}
    if blank {
        app.local_settings.tui.suggestions.automatic = Some(false);
        app.chat_widget.local_settings.tui.suggestions.automatic = Some(false);
        app.chat_widget.insert_str("/suggest cover retries");
        app.chat_widget
            .handle_key_event(crossterm::event::KeyCode::Enter.into());
    } else {
        let _: TurnStartResponse = app_server
            .request_handle()
            .request_typed(ClientRequest::TurnStart {
                request_id: RequestId::String("parent-turn".into()),
                params: TurnStartParams {
                    thread_id: thread_id.to_string(),
                    service_tier: (scenario == Scenario::Success).then(|| Some("priority".into())),
                    effort: matches!(scenario, Scenario::Success | Scenario::TemporaryLow)
                        .then_some(codex_protocol::openai_models::ReasoningEffort::High),
                    input: vec![UserInput::Text {
                        text: "Fix the timeout".into(),
                        text_elements: vec![],
                    }],
                    ..Default::default()
                },
            })
            .await?;
    }
    let mut fork_response = None;
    let mut cancellation = tokio_util::sync::CancellationToken::new();
    let hidden_id = loop {
        tokio::select! {
            _ = cancellation.cancelled(), if scenario != Scenario::Timeout => {
                panic!("Codex canceled the suggestion before returning a result");
            }
            Some(event) = event_rx.recv() => {
                match &event {
                    AppEvent::GeneratePromptSuggestion(request) => {
                        cancellation = request.cancellation.clone();
                        let text = if uses_sample {
                            "Add a regression test"
                        } else {
                            r#"{"suggestion":"Add a regression test"}"#
                        };
                        let response = responses::sse(vec![
                            responses::ev_response_created("prediction"),
                            responses::ev_assistant_message("suggestion", text),
                            responses::ev_completed("prediction"),
                        ]);
                        fork_response = Some(responses::mount_sse_once(&server, response).await);
                    }
                    AppEvent::PromptSuggestionStarted { request, .. } if scenario == Scenario::Timeout => {
                        // Withhold registration until the simulated deadline cancels the request.
                        tokio::time::pause();
                        tokio::time::advance(SUGGESTION_TIMEOUT + Duration::from_millis(1)).await;
                        tokio::task::yield_now().await;
                        tokio::time::resume();
                        assert!(request.cancellation.is_cancelled());
                    }
                    AppEvent::PromptSuggestionFinished { temporary_thread_id, .. } => {
                        let id = *temporary_thread_id;
                        app.handle_event(&mut tui, &mut app_server, event).await?;
                        break id;
                    }
                    _ => {}
                }
                let starting = matches!(event, AppEvent::GeneratePromptSuggestion(_));
                app.handle_event(&mut tui, &mut app_server, event).await?;
                if starting {
                    let pending = crate::chatwidget::tests::helpers::render_bottom_popup(&app.chat_widget, 80);
                    assert!(pending.contains("Generating suggestion…"), "{pending}");
                }
            }
            Some(event) = app_server.next_event() => {
                app.handle_backend_event(&app_server, event).await;
                app.drain_active_thread_events(&mut tui).await?;
            }
        }
    };
    assert!(app.threads.fork.prompt_requests.is_empty());
    assert_eq!(hidden_id.is_none(), uses_sample);
    if let Some(hidden_id) = hidden_id {
        assert!(!app.threads.thread_event_channels.contains_key(&hidden_id));
        assert_eq!(app.backend_registry.owner(hidden_id), None);
        let detached: codex_app_server_protocol::ThreadUnsubscribeResponse = app_server
            .request_handle()
            .request_typed(ClientRequest::ThreadUnsubscribe {
                request_id: RequestId::String("verify-cleanup".into()),
                params: codex_app_server_protocol::ThreadUnsubscribeParams {
                    thread_id: hidden_id.to_string(),
                },
            })
            .await?;
        assert!(matches!(
            detached.status,
            codex_app_server_protocol::ThreadUnsubscribeStatus::NotSubscribed
                | codex_app_server_protocol::ThreadUnsubscribeStatus::NotLoaded
        ));
    }
    if scenario == Scenario::Timeout {
        assert!(
            fork_response
                .expect("pending request")
                .requests()
                .is_empty()
        );
        assert!(!app.chat_widget.has_prompt_suggestion());
        return Ok(());
    }
    let response = fork_response
        .expect("generation requested")
        .single_request();
    if blank {
        assert!(
            response.body_json()["input"]
                .to_string()
                .contains("cover retries")
        );
        assert!(
            response.body_json()["tools"]
                .as_array()
                .is_none_or(Vec::is_empty)
        );
        assert_eq!(
            app.chat_widget.composer_draft_snapshot().text,
            "Add a regression test"
        );
        assert_eq!(
            server
                .received_requests()
                .await
                .expect("model requests")
                .len(),
            1
        );
        return Ok(());
    }
    let requests = [
        parent_response.expect("parent request").single_request(),
        response,
    ];
    let parent = requests[0].body_json();
    let fork = requests[1].body_json();
    assert_eq!(parent["model"], "gpt-5.2");
    if override_model {
        assert_eq!(fork["model"], "gpt-5.1");
        assert_eq!(
            requests[1].header("authorization").as_deref(),
            Some("Bearer codex-tui")
        );
        assert_ne!(
            requests[0].header("authorization"),
            requests[1].header("authorization")
        );
    } else {
        assert_eq!(fork["model"], parent["model"]);
    }
    assert_eq!(fork["service_tier"], parent["service_tier"]);
    if scenario == Scenario::TemporaryLow {
        assert_eq!(parent["reasoning"]["effort"], "high");
        assert_eq!(fork["reasoning"]["effort"], "low");
    } else {
        assert_eq!(fork["reasoning"]["effort"], parent["reasoning"]["effort"]);
    }
    assert!(parent["tools"].to_string().contains("spawn_agent"));
    if uses_sample {
        // [ag] Samples inherit the parent catalog except for local chat access.
        let mut expected = parent["tools"].clone();
        let tools = expected.as_array_mut().expect("parent tool catalog");
        // This parent uses only the chat server. Its resource helpers also disappear.
        for name in [
            "mcp__codex_threads",
            "list_mcp_resources",
            "list_mcp_resource_templates",
            "read_mcp_resource",
        ] {
            let index = tools
                .iter()
                .position(|tool| tool["name"] == name)
                .expect(name);
            tools.remove(index);
        }
        assert_eq!(fork["tools"], expected);
        assert_eq!(fork["instructions"], parent["instructions"]);
        assert_eq!(fork["prompt_cache_key"], parent["prompt_cache_key"]);
    } else {
        assert!(fork["tools"].as_array().is_none_or(Vec::is_empty));
    }
    let input = fork["input"].to_string();
    assert!(input.contains("Fix the timeout"));
    assert!(input.contains("Fixed the timeout."));
    if matches!(scenario, Scenario::TemporarySide | Scenario::SavedSide) {
        assert!(input.contains("Investigate service latency"));
        assert!(input.contains("<side_conversation>"));
        assert!(input.contains("Side conversation boundary."));
        assert!(input.contains("Side question 1"));
        assert!(input.contains("Side answer 9"));
    }
    assert!(app.chat_widget.composer_is_empty());
    assert!(
        crate::chatwidget::tests::helpers::render_bottom_popup(&app.chat_widget, /*width*/ 80)
            .contains("Add a regression test")
    );
    if rename {
        app.chat_widget.local_settings.tui.suggestions.automatic = Some(false);
        app.chat_widget
            .local_settings
            .tui
            .feature_models
            .chat_titles = Some(codex_config::types::FeatureModel::Fixed(
            codex_config::config_toml::delegation::Target {
                provider: "background".into(),
                model: "gpt-5.4".into(),
            },
        ));
        for (text, expected) in [
            ("invalid", "Timeout fix"),
            (r#"{"title":"Fix daemon updates."}"#, "Timeout fix"),
            (r#"{"title":"fix-daemon-updates"}"#, "fix-daemon-updates"),
            (r#"{"title":"fix-daemon-updates"}"#, "fix-daemon-updates"),
        ] {
            let current = app.chat_widget.thread_name().expect("existing title");
            let sample = responses::mount_sse_once(
                &server,
                responses::sse(vec![
                    responses::ev_response_created("title"),
                    responses::ev_assistant_message("name", text),
                    responses::ev_completed("title"),
                ]),
            )
            .await;
            app.chat_widget.apply_external_edit("/rename".into());
            app.chat_widget
                .handle_key_event(crossterm::event::KeyCode::Enter.into());
            while app.threads.pending_thread_titles.is_empty() {
                let event = event_rx.try_recv().expect("one Enter must start /rename");
                app.handle_event(&mut tui, &mut app_server, event).await?;
            }
            let mut unchanged_notice = false;
            loop {
                tokio::select! {
                    Some(event) = event_rx.recv() => {
                        if let AppEvent::InsertHistoryCell(cell) = &event {
                            unchanged_notice |= cell.display_lines(100).iter().any(|line|
                                line.to_string().contains("The model suggested the current title"));
                        }
                        app.handle_event(&mut tui, &mut app_server, event).await?;
                        if app.threads.pending_thread_titles.is_empty() && app.threads.renames.is_empty() { break; }
                    }
                    Some(event) = app_server.next_event() => {
                        app.handle_backend_event(&app_server, event).await;
                        app.drain_active_thread_events(&mut tui).await?;
                    }
                }
            }
            let request = sample.single_request();
            assert_eq!(
                request.header("authorization").as_deref(),
                Some("Bearer codex-tui")
            );
            let body = request.body_json();
            assert_eq!(body["model"], "gpt-5.4");
            let input = body["input"].to_string();
            assert!(input.contains("Fixed the timeout."));
            assert!(input.contains("current task"));
            assert!(input.contains(&current));
            assert_eq!(unchanged_notice, current == "fix-daemon-updates");
            assert_eq!(
                app_server
                    .thread_read(thread_id, /*include_turns*/ false)
                    .await?
                    .name
                    .as_deref(),
                Some(expected)
            );
        }
    }
    Ok(())
}
