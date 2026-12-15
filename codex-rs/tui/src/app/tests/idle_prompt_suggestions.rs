// [ag] Verify that reopened, forked, and side chats display a prompt suggestion before their first local message.
use super::*;
use crate::app_server_session::ResumeModelSettings;
use crate::app_server_session::SideChatStorage;
use core_test_support::responses;
use pretty_assertions::assert_eq;

#[derive(Clone, Copy, PartialEq)]
enum Opening {
    Resume,
    Fork,
    Side(SideChatStorage),
}

#[tokio::test]
async fn ag_resume_shows_a_suggestion_after_mcp_startup() -> Result<()> {
    check_opening(Opening::Resume).await
}

#[tokio::test]
async fn ag_fork_shows_a_suggestion_from_inherited_history() -> Result<()> {
    check_opening(Opening::Fork).await
}

#[tokio::test]
async fn ag_saved_side_chat_shows_a_suggestion_before_its_first_turn() -> Result<()> {
    check_opening(Opening::Side(SideChatStorage::Attached)).await
}

#[tokio::test]
async fn ag_temporary_side_chat_shows_a_suggestion_before_its_first_turn() -> Result<()> {
    check_opening(Opening::Side(SideChatStorage::Temporary)).await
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
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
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
        Opening::Side(_) => started,
    };
    app.enqueue_primary_thread_session(started.session, started.turns)
        .await?;
    if let Opening::Side(storage) = opening {
        Box::pin(app.handle_start_side(
            &mut tui,
            &mut server,
            parent,
            None,
            crate::app_event::SideStartMode::New,
        ))
        .await?;
        let child = app.active_thread_id().expect("active side chat");
        assert_eq!(app.threads.side_threads[&child].storage, storage);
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

    let mcp = |status| {
        ServerNotification::McpServerStatusUpdated(McpServerStatusUpdatedNotification {
            thread_id: Some(parent.to_string()),
            environment_id: None,
            name: "tools".to_owned(),
            status,
            duration_ms: None,
            error: None,
            failure_reason: None,
        })
    };
    if opening == Opening::Resume {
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
                if let AppEvent::GeneratePromptSuggestion(request) = &event {
                    cancellation = request.cancellation.clone();
                }
                let finished = matches!(event, AppEvent::PromptSuggestionFinished { .. });
                boxed_future!(app.handle_event(&mut tui, &mut server, event)).await?;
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
    if opening == Opening::Resume {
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
    server.shutdown().await?;
    Ok(())
}
