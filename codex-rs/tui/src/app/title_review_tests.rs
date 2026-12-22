use super::*;
use crate::app::tests::make_test_app_with_channels;
use crate::app::tests::test_thread_session;
use crate::backend_id::BackendId;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudOperation;
use codex_app_server_protocol::ClientRequest;
use pretty_assertions::assert_eq;
use serde_json::json;

#[tokio::test]
async fn ag_title_review_counts_once_and_restores_ownership() -> color_eyre::Result<()> {
    let home = tempfile::tempdir()?;
    let reopen = || TitleHistory {
        path: Some(home.path().join("thread.json")),
        ..Default::default()
    };
    let history = reopen();
    let plan = Some(("plan".into(), true));
    assert_eq!(history.checkpoint(plan.clone(), false).await, None);
    // The first plan completes before the title model answers.
    assert_eq!(history.checkpoint(plan.clone(), true).await, None);
    history.saved(Some("fix-login-timeout".into())).await;
    assert_eq!(
        history.checkpoint(None, false).await,
        Some(("plan".into(), "fix-login-timeout".into()))
    );
    assert_eq!(history.checkpoint(None, false).await, None);
    for n in 2..=4 {
        assert_eq!(
            history
                .checkpoint(Some((n.to_string(), false)), false)
                .await,
            None
        );
    }
    let resumed = reopen();
    assert_eq!(
        resumed.checkpoint(Some(("4".into(), true)), false).await,
        None
    );
    assert_eq!(
        resumed.checkpoint(Some(("5".into(), false)), false).await,
        Some(("5".into(), "fix-login-timeout".into()))
    );
    resumed.saved(None).await;
    let manual = reopen();
    assert_eq!(manual.checkpoint(plan.clone(), false).await, None);
    manual.saved(Some("debug-ci-failures".into())).await;
    assert_eq!(
        reopen().checkpoint(plan, false).await,
        Some(("plan".into(), "debug-ci-failures".into()))
    );
    Ok(())
}

#[tokio::test]
async fn ag_title_review_only_saves_a_changed_valid_title() -> color_eyre::Result<()> {
    let (client, mut commands, _events) = CloudClient::channel(8);
    let owner = BackendId::new();
    let mut server = AppServerSession::new(
        owner,
        AppServerClient::Cloud(client),
        crate::app_server_session::ThreadParamsMode::Cloud,
    );
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.bind_test_backend(owner);
    let mut tui = crate::tui::test_support::make_test_tui()?;
    let id = ThreadId::new();
    let mut session = test_thread_session(id, app.config.cwd.to_path_buf());
    let original = "fix-login-timeout";
    session.thread_name = Some(original.into());
    app.enqueue_primary_thread_session(session, vec![]).await?;
    app.chat_widget
        .on_thread_name_updated(id, Some(original.into()));
    app.chat_widget.local_settings.tui.suggestions.automatic = Some(false);
    app.chat_widget.local_settings.tui.chat_titles.model = Some("titles".into());
    app.chat_widget.apply_external_edit("unsent draft".into());
    app.title_history(owner.thread(id))
        .saved(Some(original.into()))
        .await;

    for (turn, response) in [
        (1, original),
        (2, "Invalid title"),
        (5, "debug-ci-failures"),
    ] {
        if turn == 5 {
            for n in 3..5 {
                app.review_thread_title(&mut server, id, Some((n.to_string(), false)))
                    .await;
            }
        }
        let turn_id = turn.to_string();
        app.handle_event(
            &mut tui,
            &mut server,
            AppEvent::TitleTurnCompleted {
                thread_id: id,
                turn_id: turn_id.clone(),
                proposed_plan: true,
            },
        )
        .await?;
        assert!(
            app.threads
                .pending_thread_titles
                .contains_key(&(id, ThreadTitleDestination::Review))
        );
        let command = commands.recv().await.expect("title sample");
        let CloudOperation::Request(request) = command.operation else {
            panic!("expected request")
        };
        let ClientRequest::ThreadSample { params, .. } = *request else {
            panic!("expected thread/sample")
        };
        assert_eq!(params.expected_turn_id, turn_id);
        assert_eq!(params.model.as_deref(), Some("titles"));
        assert!(!params.allow_in_progress_turn);
        assert!(params.prompt.contains(original));
        command
            .response
            .send(Ok(Ok(json!({
                "sourceTurnId": turn_id, "responseId": "response",
                "text": json!({"title":response}).to_string()
            }))))
            .unwrap();
        if turn == 5 {
            let read = commands.recv().await.expect("check saved title");
            assert!(
                matches!(read.operation, CloudOperation::Request(request) if matches!(*request, ClientRequest::ThreadRead { .. }))
            );
            let mut thread = crate::app::agents_overview::tests::overview_thread(
                id,
                None,
                "",
                codex_app_server_protocol::ThreadStatus::Idle,
            );
            thread.name = Some(original.into());
            read.response
                .send(Ok(Ok(json!({"thread":thread}))))
                .unwrap();
            let write = commands.recv().await.expect("save changed title");
            let CloudOperation::Request(request) = write.operation else {
                panic!("expected request")
            };
            let ClientRequest::ThreadSetName { params, .. } = *request else {
                panic!("expected thread/name/set")
            };
            assert_eq!(params.name, response);
            assert_eq!(params.thread_id, id.to_string());
            write.response.send(Ok(Ok(json!({})))).unwrap();
        }
        loop {
            tokio::select! {
                Some(event) = events.recv() => {
                    if matches!(event, AppEvent::GeneratedThreadTitle { .. }) {
                        app.handle_event(&mut tui, &mut server, event).await?;
                        break;
                    }
                }
                Some(_) = commands.recv() => panic!("unexpected title request"),
            }
        }
        assert!(app.threads.pending_thread_titles.is_empty());
        assert_eq!(app.chat_widget.composer_text_with_pending(), "unsent draft");
    }
    Ok(())
}
