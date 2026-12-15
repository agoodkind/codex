//! Incoming events cannot use a colliding native thread ID to mutate another backend's state.

use super::*;
use crate::app::agents_overview::tests::overview_thread;
use crate::app_event::AgentsOverviewThreadRefresh;
use crate::app_server_session::AppServerSessionEvent;
use crate::backend_id::BackendId;
use codex_app_server_client::AppServerEvent;
use codex_app_server_protocol::AccountRateLimitsUpdatedNotification;
use codex_app_server_protocol::AccountUpdatedNotification;
use codex_app_server_protocol::ThreadStatus;
use pretty_assertions::assert_eq;
use std::collections::HashMap;

// [ag] Changing one conversation's server must leave all other editors usable.
#[tokio::test]
async fn ag_thread_update_locks_only_the_affected_chat_and_preserves_its_draft() {
    use crate::chatwidget::tests::helpers::render_bottom_popup;
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_protocol::ThreadServerChangedNotification;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let id = ThreadId::new();
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(id);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    app.chat_widget.handle_paste("unsent work".into());
    let (client, _requests, _notifications) = CloudClient::channel(2);
    let server = AppServerSession::new(
        owner,
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Remote,
    );
    let other = ThreadId::new();
    for (thread, updating, version, locked) in [
        (other, true, "1.0.0+ag.8", false),
        (id, true, "1.0.0+ag.8", true),
        (other, false, "1.0.0+ag.9", true),
        (id, false, "1.0.0+ag.9", false),
    ] {
        let notification =
            ServerNotification::ThreadServerChanged(ThreadServerChangedNotification {
                thread_id: thread.to_string(),
                version: version.to_string(),
                retiring: false,
                updating,
            });
        app.handle_polled_backend_event(
            &server,
            owner,
            &mut HashMap::new(),
            AppServerSessionEvent {
                backend_id: owner,
                event: AppServerEvent::ServerNotification(Box::new(notification)),
            },
        )
        .await;
        let frame = render_bottom_popup(&app.chat_widget, 80);
        assert_eq!(frame.contains("Update in progress, please wait."), locked);
        assert_eq!(frame.contains("unsent work"), !locked);
        let closed =
            ServerNotification::ThreadClosed(codex_app_server_protocol::ThreadClosedNotification {
                thread_id: id.to_string(),
            });
        assert_eq!(app.handle_thread_server_event(owner, &closed), locked);
        assert!(!app.handle_thread_server_event(BackendId::new(), &closed));
    }
    assert_eq!(
        app.chat_widget.thread_server().unwrap().version,
        "1.0.0+ag.9"
    );
}

// [ag] A close from the source must not end a view that the successor will adopt.
#[tokio::test]
async fn ag_handoff_keeps_the_live_editor_and_ignores_the_source_close() {
    use crate::chatwidget::tests::helpers::render_bottom_popup;
    use codex_app_server_protocol::ThreadServerChangedNotification;

    let (mut app, _events, mut ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let id = ThreadId::new();
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(id);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    let mut server = ThreadServerChangedNotification {
        thread_id: id.to_string(),
        version: "1.0.0+ag.15".into(),
        retiring: true,
        updating: false,
    };
    let close =
        ServerNotification::ThreadClosed(codex_app_server_protocol::ThreadClosedNotification {
            thread_id: id.to_string(),
        });
    app.update_thread_server(owner, &server);
    assert!(app.handle_thread_server_event(owner, &close));
    app.chat_widget.handle_paste("during migration".into());
    let frame = render_bottom_popup(&app.chat_widget, 80);
    assert!(frame.contains("during migration"), "{frame}");
    assert!(!frame.contains("Update in progress"));
    server.retiring = false;
    server.version = "1.0.0+ag.16".into();
    app.update_thread_server(owner, &server);
    assert!(!app.handle_thread_server_event(owner, &close));
    assert_eq!(
        app.chat_widget.composer_text_with_pending(),
        "during migration"
    );
    assert!(
        !std::iter::from_fn(|| ops.try_recv().ok()).any(|op| matches!(op, Op::UserTurn { .. }))
    );
}

// [ag] A writer notice remains valid outside the affected conversation's update.
#[tokio::test]
async fn ag_handoff_shows_the_update_notice_only_for_the_affected_writer() {
    use crate::chatwidget::tests::helpers::render_bottom_popup;
    use codex_app_server_protocol::ThreadServerChangedNotification;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let id = ThreadId::new();
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(id);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    app.chat_widget.show_external_writer_thread();
    let other = ThreadId::new();
    for (thread, updating, expected) in [(other, true, false), (id, true, true), (id, false, false)]
    {
        app.update_thread_server(
            owner,
            &ThreadServerChangedNotification {
                thread_id: thread.to_string(),
                version: "1.0.0+ag.15".into(),
                retiring: updating,
                updating,
            },
        );
        let frame = render_bottom_popup(&app.chat_widget, 80);
        assert_eq!(
            frame.contains("Update in progress, please wait."),
            expected,
            "{frame}"
        );
        assert_eq!(frame.contains("open in another app"), !expected, "{frame}");
    }
}

// [ag] Exercise app-level key routing before the composer can consume a quit key.
#[tokio::test]
async fn ag_update_keeps_read_only_exit_keys_available() -> Result<()> {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    for offline in [false, true] {
        for key in [
            KeyEvent::from(KeyCode::Char('q')),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let (mut app, mut events, _ops) = make_test_app_with_channels().await;
            let owner = BackendId::new();
            let id = ThreadId::new();
            app.bind_test_backend(owner);
            app.configure_test_thread_quiet(id);
            let sender = app.app_event_tx.clone();
            app.chat_widget
                .rebind_parked_view(&sender, owner.thread(id));
            app.chat_widget.view_id().set_parked_key(None);
            app.chat_widget.handle_paste("keep this draft".into());
            app.set_daemon_updating(owner, true);
            app.reconnect.offline = offline;
            let (client, _requests, _notices) = CloudClient::channel(1);
            let mut session = AppServerSession::new(
                owner,
                AppServerClient::Cloud(client),
                crate::ThreadParamsMode::Remote,
            );
            let mut tui = crate::tui::test_support::make_test_tui()?;
            let control = app
                .handle_tui_event(&mut tui, &mut session, TuiEvent::Key(key))
                .await?;
            assert!(
                matches!(control, AppRunControl::Exit(ExitReason::UserRequested))
                    || std::iter::from_fn(|| events.try_recv().ok())
                        .any(|event| matches!(event, AppEvent::Exit(ExitMode::Immediate))),
                "offline={offline} key={key:?}"
            );
            assert_eq!(
                app.chat_widget.composer_text_with_pending(),
                "keep this draft"
            );
        }
    }
    Ok(())
}

// [ag] Check both active and parked connections when the updater cancels a restart.
#[tokio::test]
async fn ag_update_notice_tracks_daemon_events() {
    use crate::chatwidget::tests::helpers::render_bottom_popup;
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_protocol::DaemonUpdateStatusChangedNotification;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let other = BackendId::new();
    let (client, _requests, _events) = CloudClient::channel(2);
    let server = AppServerSession::new(
        owner,
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Remote,
    );
    let sender = app.app_event_tx.clone();
    app.app_server_backend_id = Some(owner);
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(ThreadId::new()));
    app.chat_widget.view_id().set_parked_key(None);
    app.chat_widget.handle_paste("unsent work".into());
    for displayed in [owner, other] {
        for updating in [true, false] {
            let notification = ServerNotification::DaemonUpdateStatusChanged(
                DaemonUpdateStatusChangedNotification { updating },
            );
            app.handle_polled_backend_event(
                &server,
                displayed,
                &mut HashMap::new(),
                AppServerSessionEvent {
                    backend_id: owner,
                    event: AppServerEvent::ServerNotification(Box::new(notification)),
                },
            )
            .await;
            let frame = render_bottom_popup(&app.chat_widget, 80);
            assert_eq!(frame.contains("Update in progress, please wait."), updating);
            assert_eq!(frame.contains("unsent work"), !updating);
        }
    }
}

#[tokio::test]
async fn background_archive_and_delete_remove_only_owned_rows() -> Result<()> {
    let (mut app, _events, _) = make_test_app_with_channels().await;
    let (server, _, proxy) =
        session_lifecycle_requests::start_recording_remote_app_server(&app.config).await?;
    let owner = server.backend_id();
    let displayed = BackendId::new();
    let collision = ThreadId::new();
    assert!(app.backend_registry.observe(displayed, collision));
    let collision_row = overview_thread(
        collision,
        /*parent_thread_id*/ None,
        "other backend",
        ThreadStatus::Idle,
    );
    app.threads
        .overview
        .threads
        .insert(collision, Some(collision_row.clone()));

    for (index, deleted) in [false, true].into_iter().enumerate() {
        let id = ThreadId::new();
        assert!(app.backend_registry.observe(owner, id));
        let row = overview_thread(
            id,
            /*parent_thread_id*/ None,
            "owned row",
            ThreadStatus::Idle,
        );
        app.threads.overview.threads.insert(id, Some(row.clone()));
        let request_id = uuid::Uuid::new_v4();
        app.agents_overview.active_refresh = Some((request_id, owner));
        for target in [id, collision] {
            let notification = if deleted {
                ServerNotification::ThreadDeleted(serde_json::from_value(
                    serde_json::json!({ "threadId": target.to_string() }),
                )?)
            } else {
                ServerNotification::ThreadArchived(serde_json::from_value(
                    serde_json::json!({ "threadId": target.to_string() }),
                )?)
            };
            app.handle_polled_backend_event(
                &server,
                displayed,
                &mut HashMap::new(),
                AppServerSessionEvent {
                    backend_id: owner,
                    event: AppServerEvent::ServerNotification(Box::new(notification)),
                },
            )
            .await;
        }
        assert!(!app.threads.overview.threads.contains_key(&id));
        assert!(app.threads.overview.threads.contains_key(&collision));
        assert!(app.agents_overview.active_refresh.is_none());
        assert_eq!(app.agents_overview.refill_count(displayed), 0);
        assert_eq!(app.agents_overview.refill_count(owner), index + 1);
        app.apply_agents_overview_thread_refresh(
            &server,
            request_id,
            Ok(AgentsOverviewThreadRefresh {
                cleared_unread: Vec::new(),
                threads: HashMap::from([(id, Some((row, false, None)))]),
                last_messages: HashMap::new(),
                recent_seed_complete: true,
                discovery: None,
                pinned_thread_ids: None,
            }),
        );
        assert!(!app.threads.overview.threads.contains_key(&id));
        assert_eq!(
            app.threads.overview.threads.get(&collision),
            Some(&Some(collision_row.clone()))
        );
        if !deleted {
            let notification = ServerNotification::ThreadUnarchived(serde_json::from_value(
                serde_json::json!({ "threadId": id.to_string() }),
            )?);
            app.handle_polled_backend_event(
                &server,
                displayed,
                &mut HashMap::new(),
                AppServerSessionEvent {
                    backend_id: owner,
                    event: AppServerEvent::ServerNotification(Box::new(notification)),
                },
            )
            .await;
            assert!(!app.threads.overview.removed_threads.contains(&id));
        }
    }
    let owned = ThreadId::new();
    assert!(app.backend_registry.observe(owner, owned));
    for target in [collision, owned] {
        let request = exec_approval_request(target, "turn", "item", /*approval_id*/ None);
        app.threads
            .pending_app_server_requests
            .note_server_request(&request);
        app.threads.overview.dispatched_requests.insert(
            target,
            vec![
                super::super::app_server_requests::BufferedServerRequest::new(
                    request.clone(),
                    &server.request_handle(),
                ),
            ],
        );
        let channel = ThreadEventChannel::new(/*capacity*/ 4);
        channel.store.lock().await.push_request(request.clone());
        app.threads.thread_event_channels.insert(target, channel);
        app.handle_polled_backend_event(
            &server,
            displayed,
            &mut HashMap::new(),
            AppServerSessionEvent {
                backend_id: owner,
                event: AppServerEvent::ServerNotification(Box::new(
                    ServerNotification::ServerRequestResolved(
                        codex_app_server_protocol::ServerRequestResolvedNotification {
                            thread_id: target.to_string(),
                            request_id: request.id().clone(),
                        },
                    ),
                )),
            },
        )
        .await;
        let remains = target == collision;
        assert_eq!(
            (
                app.threads
                    .pending_app_server_requests
                    .contains_server_request(&request),
                !app.threads.overview.dispatched_requests[&target].is_empty(),
                !app.threads.thread_event_channels[&target]
                    .store
                    .lock()
                    .await
                    .pending_replay_requests()
                    .is_empty()
            ),
            (remains, remains, remains),
        );
    }
    app.backend_registry.connect(&server);
    app.agents_overview
        .discovery
        .insert(owner, Default::default());
    app.show_more_agents_overview(&server);
    assert_eq!(
        app.agents_overview.active_refresh.map(|(_, id)| id),
        Some(owner)
    );
    assert!(!app.agents_overview.refresh_show_more);
    if let Some(task) = app.agents_overview.refresh_task.take() {
        task.abort();
    }
    server.shutdown().await?;
    proxy.await??;
    Ok(())
}

#[tokio::test]
async fn foreign_backend_events_leave_thread_cache_and_connection_untouched() -> Result<()> {
    let (mut app, mut events, _) = make_test_app_with_channels().await;
    let (mut server, requests, proxy) =
        session_lifecycle_requests::start_recording_remote_app_server(&app.config).await?;
    let id = ThreadId::new();
    app.primary_thread_id = Some(id);
    set_test_initial_prompt(&mut app, String::new());
    app.configure_test_thread(id);
    app.chat_widget
        .restore_user_message_to_composer("keep draft".into());
    app.ensure_thread_channel(id);
    app.activate_thread_channel(id).await;
    while events.try_recv().is_ok() {}
    requests.lock().unwrap().clear();
    let input = app.chat_widget.capture_thread_input_state();
    let hard_stop_generation = app.rate_limit_hard_stop_generation;
    let foreign = BackendId::new();
    let request = exec_approval_request(id, "foreign-turn", "command", /*approval_id*/ None);
    let loss: codex_app_server_protocol::ErrorNotification =
        serde_json::from_value(serde_json::json!({
            "threadId": id.to_string(), "turnId": "", "willRetry": true,
            "error": { "message": "Cloud reply stream disconnected." }
        }))?;
    for event in [
        AppServerEvent::ServerNotification(Box::new(turn_started_notification(id, "foreign-turn"))),
        AppServerEvent::ServerRequest(Box::new(request.clone())),
        AppServerEvent::ThreadStreamDisconnected(Box::new(loss.clone())),
        AppServerEvent::Lagged { skipped: 1 },
        AppServerEvent::Disconnected {
            message: "foreign disconnected".into(),
        },
    ] {
        app.handle_backend_event(
            &server,
            AppServerSessionEvent {
                backend_id: foreign,
                event,
            },
        )
        .await;
    }
    let owner = server.backend_id();
    for event in [
        AppServerEvent::Lagged { skipped: 1 },
        AppServerEvent::Disconnected {
            message: "background disconnected".into(),
        },
        AppServerEvent::ServerNotification(Box::new(ServerNotification::AccountUpdated(
            AccountUpdatedNotification {
                reason: None,
                auth_mode: None,
                plan_type: None,
            },
        ))),
        AppServerEvent::ServerNotification(Box::new(ServerNotification::AccountRateLimitsUpdated(
            AccountRateLimitsUpdatedNotification {
                rate_limits: serde_json::from_value(
                    serde_json::json!({ "spendControlReached": true }),
                )?,
            },
        ))),
    ] {
        let account_updated = matches!(
            &event,
            AppServerEvent::ServerNotification(notification)
                if matches!(notification.as_ref(), ServerNotification::AccountUpdated(_))
        );
        if account_updated {
            app.agents_overview.initialized.extend([owner, foreign]);
            app.agents_overview
                .discovery
                .insert(owner, Default::default());
            app.agents_overview.active_refresh = Some((uuid::Uuid::new_v4(), owner));
        }
        app.handle_polled_backend_event(
            &server,
            foreign,
            &mut HashMap::new(),
            AppServerSessionEvent {
                backend_id: server.backend_id(),
                event,
            },
        )
        .await;
        if account_updated {
            assert!(!app.agents_overview.discovery.contains_key(&owner));
            assert!(!app.agents_overview.initialized.contains(&owner));
            assert!(app.agents_overview.initialized.contains(&foreign));
            assert_eq!(app.agents_overview.active_refresh, None);
        }
    }
    assert!(!app.reconnect.offline);
    assert_eq!(app.rate_limit_hard_stop_generation, hard_stop_generation);
    assert!(
        !app.threads
            .pending_app_server_requests
            .contains_server_request(&request)
    );
    assert_eq!(app.chat_widget.capture_thread_input_state(), input);
    assert!(requests.lock().unwrap().is_empty());
    assert!(events.try_recv().is_err());
    {
        let store = app.threads.thread_event_channels[&id].store.lock().await;
        assert_eq!(store.active_turn_id(), None);
        assert!(store.pending_replay_requests().is_empty());
    }
    app.handle_backend_event(
        &server,
        AppServerSessionEvent {
            backend_id: server.backend_id(),
            event: AppServerEvent::ServerNotification(Box::new(turn_started_notification(
                id,
                "owned-turn",
            ))),
        },
    )
    .await;
    assert_eq!(
        app.threads.thread_event_channels[&id]
            .store
            .lock()
            .await
            .active_turn_id(),
        Some("owned-turn")
    );
    let mut tui = crate::tui::test_support::make_test_tui()?;
    app.drain_active_thread_events(&mut tui).await?;
    app.handle_backend_event(
        &server,
        AppServerSessionEvent {
            backend_id: server.backend_id(),
            event: AppServerEvent::ThreadStreamDisconnected(Box::new(loss)),
        },
    )
    .await;
    app.drain_active_thread_events(&mut tui).await?;
    let history =
        super::active_reconnect::drain_history(&mut app, &mut tui, &mut server, &mut events)
            .await?;
    insta::assert_snapshot!(history, @"");
    assert!(!app.chat_widget.thread_stream_disconnected);
    server.shutdown().await?;
    proxy.await??;
    Ok(())
}

#[tokio::test]
async fn transport_events_retain_the_session_backend() -> Result<()> {
    let app = make_test_app().await;
    let (mut server, _, proxy) =
        session_lifecycle_requests::start_recording_remote_app_server(&app.config).await?;
    let started = server.start_thread(&app.config).await?;
    server
        .thread_settings_update(codex_app_server_protocol::ThreadSettingsUpdateParams {
            thread_id: started.session.thread_id.to_string(),
            permissions: Some(":read-only".into()),
            ..Default::default()
        })
        .await?;
    let event = tokio::time::timeout(
        std::time::Duration::from_secs(/*secs*/ 5),
        server.next_event(),
    )
    .await?
    .expect("settings update emits an event");
    assert_eq!(event.backend_id, server.backend_id());
    server.shutdown().await?;
    proxy.await??;
    Ok(())
}
