use super::*;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudOperation;
use crossterm::event::KeyCode;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_daemon_startup_applies_provider_before_the_first_prompt() -> Result<()> {
    for accepted in [false, true] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        let (client, mut commands, _notifications) =
            codex_app_server_client::CloudClient::channel(1);
        let mut server = AppServerSession::new(
            crate::backend_id::BackendId::new(),
            AppServerClient::Cloud(client),
            crate::ThreadParamsMode::Embedded,
        );
        let backend = server.backend_id();
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let preset = crate::test_support::TEST_MODEL_PRESETS
            .iter()
            .find(|m| m.show_in_picker && m.model == "gpt-5.5")
            .unwrap()
            .clone();
        let mut catalog =
            crate::model_catalog::ModelCatalog::new(vec![preset.clone()], Some("openai".into()))
                .for_backend(backend, &mut Default::default());
        let mut other = preset.clone();
        other.model = "Neon".into();
        catalog.set_provider_models("gemini".into(), vec![other]);
        app.model_catalog = Arc::new(catalog);
        set_test_initial_prompt(&mut app, "Review the diff".into());
        app.bind_test_backend(backend);
        app.pending_startup_thread_start = true;
        app.chat_widget.enable_startup_picker();
        app.chat_widget
            .set_queue_submissions_until_session_configured(true);
        app.chat_widget.apply_external_edit("/model ".into());
        app.chat_widget.handle_key_event(KeyCode::Enter.into());
        let request = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::FetchModels { request_id } => Some(request_id),
                _ => None,
            })
            .expect("open /model before thread/start");
        let selection = AppEvent::ScopedModelPicker {
            backend,
            thread_id: None,
            startup_picker: Some(request),
            event: Box::new(AppEvent::SelectProviderModel {
                provider: "gemini".into(),
                model: "Neon".into(),
                effort: Some(ReasoningEffortConfig::Medium),
            }),
        };
        Box::pin(app.handle_event(&mut tui, &mut server, selection)).await?;
        app.chat_widget.dismiss_stale_model_picker();
        app.chat_widget.settle_startup_picker();
        assert!(commands.try_recv().is_err());
        let thread_id = ThreadId::new();
        let mut session = test_thread_session(thread_id, app.config.cwd.to_path_buf());
        session.model = preset.model;
        session.model_provider_id = "openai".into();
        let mut start = Box::pin(app.handle_startup_thread_started(
            &mut server,
            Ok(AppServerStartedThread {
                session,
                turns: Vec::new(),
                blocks_direct_input: false,
                task_tools_available: false,
            }),
        ));
        let request = tokio::select! {
            result = &mut start => panic!("startup completed before the model update: {result:?}"),
            command = commands.recv() => command.unwrap(),
        };
        let CloudOperation::Request(operation) = request.operation else {
            panic!("expected a thread settings request");
        };
        let codex_app_server_protocol::ClientRequest::ThreadSettingsUpdate { params, .. } =
            *operation
        else {
            panic!("expected a thread settings update");
        };
        assert_eq!(params.thread_id, thread_id.to_string());
        assert_eq!(params.model_provider.as_deref(), Some("gemini"));
        assert_eq!(params.model.as_deref(), Some("Neon"));
        assert_eq!(params.effort, Some(ReasoningEffortConfig::Medium));
        assert!(!std::iter::from_fn(|| events.try_recv().ok()).any(is_turn));
        if accepted {
            request
                .response
                .send(Ok(Ok(serde_json::json!({}))))
                .unwrap();
        } else {
            request
                .response
                .send(Err(std::io::Error::other("key unavailable")))
                .unwrap();
        }
        start.await?;
        let turn = std::iter::from_fn(|| events.try_recv().ok()).find_map(|event| match event {
            AppEvent::SubmitThreadOp {
                op: Op::UserTurn { model, effort, .. },
                ..
            }
            | AppEvent::CodexOp(Op::UserTurn { model, effort, .. }) => Some((model, effort)),
            _ => None,
        });
        if accepted {
            assert_eq!(
                turn,
                Some(("Neon".into(), Some(ReasoningEffortConfig::Medium)))
            );
        } else {
            assert_eq!(turn, None);
            assert_eq!(
                app.chat_widget.composer_text_with_pending(),
                "Review the diff"
            );
        }
    }
    Ok(())
}

fn is_turn(event: AppEvent) -> bool {
    matches!(
        event,
        AppEvent::SubmitThreadOp {
            op: Op::UserTurn { .. },
            ..
        } | AppEvent::CodexOp(Op::UserTurn { .. })
    )
}

#[tokio::test]
async fn ag_daemon_startup_escape_keeps_the_original_model_and_submits_once() -> Result<()> {
    for escape_first in [true, false] {
        let (mut app, mut events, _ops) = make_test_app_with_channels().await;
        let (client, mut commands, _notifications) =
            codex_app_server_client::CloudClient::channel(1);
        let mut server = AppServerSession::new(
            crate::backend_id::BackendId::new(),
            AppServerClient::Cloud(client),
            crate::ThreadParamsMode::Embedded,
        );
        let backend = server.backend_id();
        let mut tui = crate::tui::test_support::make_test_tui()?;
        let preset = crate::test_support::TEST_MODEL_PRESETS
            .iter()
            .find(|m| m.show_in_picker && m.model == "gpt-5.5")
            .unwrap()
            .clone();
        app.model_catalog = Arc::new(
            crate::model_catalog::ModelCatalog::new(vec![preset.clone()], Some("openai".into()))
                .for_backend(backend, &mut Default::default()),
        );
        set_test_initial_prompt(&mut app, "Review the diff".into());
        app.bind_test_backend(backend);
        app.pending_startup_thread_start = true;
        app.chat_widget.enable_startup_picker();
        app.chat_widget
            .set_queue_submissions_until_session_configured(true);
        let mut pump = crate::startup_draft::tests::startup_test_pump(
            [
                crate::tui::TuiEvent::Paste("/model".into()),
                crate::tui::TuiEvent::Key(KeyCode::Enter.into()),
            ]
            .into_iter(),
        );
        pump.flush_pending_events(&mut tui).await?;
        let mut confirmed = pump.take_submission_intent();
        let mut draft = Some(pump.into_draft());
        app.chat_widget
            .restore_startup_input_when_ready(&mut draft, &mut confirmed);
        let request_id = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| {
                let event = app.route_thread_view_event(&tui, &server, event)?;
                assert!(!matches!(
                    event,
                    AppEvent::CodexOp(Op::UserTurn { .. })
                        | AppEvent::SubmitThreadOp {
                            op: Op::UserTurn { .. },
                            ..
                        }
                ));
                match event {
                    AppEvent::FetchModels { request_id } => Some(request_id),
                    _ => None,
                }
            })
            .expect("the startup draft opens /model");
        app.chat_widget.on_picker_providers(
            request_id,
            ["openai", "gemini"]
                .map(|id| crate::app_event::PickerProvider {
                    id: id.to_owned(),
                    name: id.to_owned(),
                    account: None,
                })
                .into(),
        );
        Box::pin(app.handle_event(
            &mut tui,
            &mut server,
            AppEvent::ModelsLoaded {
                request_id,
                result: Ok(vec![preset.clone()]),
            },
        ))
        .await?;
        let menu = render_bottom_popup(&app.chat_widget, 100);
        assert!(menu.contains("Select provider"), "{menu}");
        let mut settled = false;
        if escape_first {
            app.chat_widget.handle_key_event(KeyCode::Esc.into());
            assert!(
                app.chat_widget.no_modal_or_popup_active(),
                "After Esc: {}",
                render_bottom_popup(&app.chat_widget, 100)
            );
            while let Ok(event) = events.try_recv() {
                let Some(event) = app.route_thread_view_event(&tui, &server, event) else {
                    continue;
                };
                if matches!(
                    event,
                    AppEvent::SettingsSelectionClosed | AppEvent::SettingsSelectionSettled
                ) {
                    settled |= matches!(event, AppEvent::SettingsSelectionSettled);
                    Box::pin(app.handle_event(&mut tui, &mut server, event)).await?;
                } else {
                    assert!(!is_turn(event), "cannot send a turn before thread/start");
                }
            }
            assert!(settled, "Esc must release the picker before thread/start");
        }
        let mut session = test_thread_session(ThreadId::new(), app.config.cwd.to_path_buf());
        session.model = preset.model.clone();
        session.model_provider_id = "openai".into();
        Box::pin(app.handle_startup_thread_started(
            &mut server,
            Ok(AppServerStartedThread {
                session,
                turns: Vec::new(),
                blocks_direct_input: false,
                task_tools_available: false,
            }),
        ))
        .await?;
        if !escape_first {
            assert!(!app.chat_widget.no_modal_or_popup_active());
            app.chat_widget.handle_key_event(KeyCode::Esc.into());
        }
        assert!(app.chat_widget.no_modal_or_popup_active());
        let mut turns = 0;
        while let Ok(event) = events.try_recv() {
            let Some(event) = app.route_thread_view_event(&tui, &server, event) else {
                continue;
            };
            match event {
                AppEvent::SettingsSelectionClosed | AppEvent::SettingsSelectionSettled => {
                    settled |= matches!(event, AppEvent::SettingsSelectionSettled);
                    Box::pin(app.handle_event(&mut tui, &mut server, event)).await?;
                }
                AppEvent::SubmitThreadOp {
                    op: Op::UserTurn { model, .. },
                    ..
                }
                | AppEvent::CodexOp(Op::UserTurn { model, .. }) => {
                    assert!(settled, "the prompt must wait for the picker to close");
                    assert_eq!(model, preset.model);
                    turns += 1;
                }
                _ => {}
            }
        }
        assert!(
            settled,
            "Esc did not settle the picker, escape_first={escape_first}"
        );
        assert_eq!(turns, 1, "escape_first={escape_first}");
        assert!(commands.try_recv().is_err());
    }
    Ok(())
}
