//! [ag] Verify the original turn ID on the actual daemon resume request.
use super::*;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_cli_restart_remembers_only_working_saved_chats_on_the_local_daemon() -> Result<()> {
    use crate::app::side::SideThreadState;
    use crate::app_server_session::SideChatStorage;

    let (mut app, _, _) = make_test_app_with_channels().await;
    let root = ThreadId::new();
    let side = ThreadId::new();
    let temporary = ThreadId::new();
    let worker = ThreadId::new();
    app.bind_thread_view(Some(root));
    app.bind_task_root(root);
    app.threads
        .side_threads
        .insert(temporary, SideThreadState::new(root));
    let mut saved = SideThreadState::new(root);
    saved.storage = SideChatStorage::Attached;
    app.threads.side_threads.insert(side, saved);
    app.agents_mut().mark_parent_owned(worker);
    for id in [root, side, temporary, worker] {
        app.ensure_thread_channel(id)
            .store
            .lock()
            .await
            .set_active_turn_id(id.to_string());
    }
    app.ensure_thread_channel(ThreadId::new());
    assert!(app.restart_turns().unwrap().is_empty());
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:12345")?,
        allow_embedded_fallback: false,
    };
    assert_eq!(
        app.restart_turns().unwrap(),
        HashMap::from([(root, root.to_string()), (side, side.to_string())])
    );
    Ok(())
}

#[tokio::test]
async fn ag_reconnect_requests_only_the_unfinished_turn() -> Result<()> {
    for canceled in [false, true] {
        let (mut app, _, _) = make_test_app_with_channels().await;
        let id = ThreadId::new();
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        app.app_server_target = AppServerTarget::LocalDaemon {
            endpoint: crate::resolve_remote_addr(&format!("ws://{}", listener.local_addr()?))?,
            allow_embedded_fallback: false,
        };
        let session = crate::start_embedded_app_server_for_picker(&app.config).await?;
        app.bind_test_backend(session.backend_id());
        app.bind_thread_view(Some(id));
        app.bind_task_root(id);
        app.configure_test_thread(id);
        {
            let mut store = app.ensure_thread_channel(id).store.lock().await;
            store.set_active_turn_id("original".into());
            if canceled {
                store.pending_interrupt_turn_id = Some("original".into());
            }
        }
        let expected = (!canceled).then_some("original");
        assert_eq!(
            app.restart_turns().unwrap().get(&id).map(String::as_str),
            expected
        );
        let cwd = app.config.cwd.clone();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let thread = json!({
                "id": id, "sessionId": id, "preview": "work", "ephemeral": false,
                "modelProvider": "openai", "createdAt": 1, "updatedAt": 2,
                "status": {"type": "idle"}, "cwd": cwd, "cliVersion": "0.0.0", "source": "cli",
                "turns": [test_turn("original", TurnStatus::Interrupted, vec![])]
            });
            serve_reconnect_requests(tokio_tungstenite::accept_async(stream).await?, |request| {
                std::future::ready(Some(match request.method.as_str() {
                    "thread/read" => json!({"result":{"thread":thread}}),
                    "thread/resume" => {
                        let params = request.params.unwrap();
                        assert_eq!(params["config"]["__codex_recover_turn"].as_str(), expected);
                        json!({"result": {
                            "thread": thread, "model": "gpt-test", "modelProvider": "openai",
                            "cwd": cwd, "approvalPolicy": "never", "approvalsReviewer": "user",
                            "sandbox": {"type": "readOnly"}, "reasoningEffort": null
                        }})
                    }
                    "thread/list" | "thread/loaded/list" => {
                        json!({"result": {"data": [], "nextCursor": null}})
                    }
                    "thread/goal/get" => json!({"result": {"goal": null}}),
                    method => panic!("unexpected reconnect request: {method}"),
                }))
            })
            .await
        });
        assert!(app.begin_reconnect());
        let reconnected = app.prepare_reconnect(&session).await?;
        assert!(reconnected.session.fork.recovery_turns.is_empty());
        reconnected.session.shutdown().await?;
        let methods = server.await??;
        assert_eq!(
            methods
                .iter()
                .filter(|method| *method == "thread/resume")
                .count(),
            1
        );
        session.shutdown().await?;
    }
    Ok(())
}
