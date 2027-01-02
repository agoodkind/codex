use super::*;
use crate::app::tests::make_test_app_with_channels;
use crate::app::tests::test_thread_session;
use crate::backend_id::BackendId;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use pretty_assertions::assert_eq;

#[tokio::test(start_paused = true)]
async fn ag_coordinated_update_keeps_one_lock_until_cli_restart_or_cancel() -> anyhow::Result<()> {
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    app.config.check_for_update_on_startup = false;
    let owner = BackendId::new();
    let id = codex_protocol::ThreadId::new();
    let mut session = test_thread_session(id, app.config.codex_home.to_path_buf());
    let path = app.config.codex_home.as_path().join("saved");
    std::fs::write(&path, b"saved")?;
    session.rollout_path = Some(path);
    app.bind_test_backend(owner);
    app.configure_test_session_quiet(session);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(id));
    app.chat_widget.view_id().set_parked_key(None);
    let mut updates = Updates::new(&app);
    updates.coordinated = Update::new(&app, /*supports_restart*/ true);
    let mut status = UpdateCountdown {
        id: uuid::Uuid::new_v4(),
        version: "99.0.0+ag.1".into(),
        restart_cli: true,
        phase: UpdatePhase::Countdown {
            deadline_ms: epoch_ms() + 10_000,
        },
    };
    updates.coordinated.result = Some((epoch_ms(), Ok(Some(status.clone()))));
    assert!(updates.update(&mut app, false, true, true, None).is_none());
    let before = render_bottom_popup(&app.chat_widget, 100);
    assert!(before.contains("restart to install updates"), "{before}");
    let paste = TuiEvent::Paste("keep this draft".into());
    assert!(!updates.control_input(&mut app, &paste));
    app.chat_widget.handle_paste("keep this draft".into());
    let after = render_bottom_popup(&app.chat_widget, 100);
    assert!(after.contains("keep this draft"), "{after}");
    assert!(after.contains("restart to install updates"), "{after}");

    let UpdatePhase::Countdown { deadline_ms } = status.phase else {
        unreachable!();
    };
    assert_eq!(
        updates.coordinated.progress(
            &mut app,
            Instant::now(),
            deadline_ms,
            None,
            &mut updates.countdown,
        ),
        Restart::Wait
    );
    assert!(!app.chat_widget.update_blocks_composer());

    let postponed_deadline = deadline_ms + 900_000;
    status.phase = UpdatePhase::Countdown {
        deadline_ms: postponed_deadline,
    };
    updates
        .coordinated
        .observe(&mut app, Some(status.clone()), deadline_ms);
    assert_eq!(
        updates.coordinated.progress(
            &mut app,
            Instant::now(),
            deadline_ms,
            None,
            &mut updates.countdown,
        ),
        Restart::Wait
    );
    assert!(!app.chat_widget.update_blocks_composer());

    updates
        .coordinated
        .observe(&mut app, Some(status.clone()), postponed_deadline);
    assert_eq!(
        updates.coordinated.progress(
            &mut app,
            Instant::now(),
            postponed_deadline,
            None,
            &mut updates.countdown,
        ),
        Restart::Wait
    );
    assert!(app.chat_widget.update_blocks_composer());

    status.phase = UpdatePhase::Updating;
    updates.coordinated.result = Some((epoch_ms(), Ok(Some(status.clone()))));
    app.set_daemon_updating(owner, true);
    app.reconnect.offline = true;
    assert!(updates.update(&mut app, false, true, true, None).is_none());
    let during = render_bottom_popup(&app.chat_widget, 100);
    assert!(during.contains("Updating Codex"), "{during}");
    assert!(!during.contains("keep this draft"), "{during}");

    status.phase = UpdatePhase::Finished { installed: true };
    app.reconnect.offline = false;
    updates.coordinated.result = Some((epoch_ms(), Ok(Some(status.clone()))));
    app.set_daemon_updating(owner, false);
    assert!(updates.update(&mut app, false, true, true, None).is_none());
    let reconnected = render_bottom_popup(&app.chat_widget, 100);
    assert!(reconnected.contains("Updating Codex"), "{reconnected}");
    assert!(!reconnected.contains("keep this draft"), "{reconnected}");
    assert!(
        !reconnected.contains("restart to install updates"),
        "{reconnected}"
    );

    let mut candidate = Countdown::start("verified-candidate".into(), Instant::now());
    candidate.version = status.version;
    updates.countdown = Some(candidate);
    assert!(updates.update(&mut app, false, true, true, None).is_some());
    updates.open_window(&mut app);
    let controls = render_bottom_popup(&app.chat_widget, 100);
    assert!(controls.contains("cancel restart"), "{controls}");
    assert!(controls.contains("Updating Codex"), "{controls}");
    assert!(updates.control_input(
        &mut app,
        &TuiEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::CONTROL)),
    ));
    let cancelled = render_bottom_popup(&app.chat_widget, 100);
    assert!(cancelled.contains("keep this draft"), "{cancelled}");
    assert!(!cancelled.contains("Updating Codex"), "{cancelled}");
    Ok(())
}

#[tokio::test]
async fn ag_coordinated_update_unlocks_after_daemon_only_restart_or_rollback() {
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let thread = codex_protocol::ThreadId::new();
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(thread);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(thread));
    app.chat_widget.view_id().set_parked_key(None);
    for (restart_cli, installed) in [(false, true), (true, false)] {
        let mut update = Update::new(&app, /*supports_restart*/ true);
        let mut status = UpdateCountdown {
            id: uuid::Uuid::new_v4(),
            version: "99.0.0+ag.1".into(),
            restart_cli,
            phase: UpdatePhase::Updating,
        };
        let mut candidate = Countdown::start("verified-candidate".into(), Instant::now());
        candidate.version = status.version.clone();
        let mut candidate = Some(candidate);
        update.observe(&mut app, Some(status.clone()), epoch_ms());
        assert_eq!(
            update.progress(&mut app, Instant::now(), epoch_ms(), None, &mut candidate),
            Restart::Wait
        );
        assert!(app.chat_widget.update_blocks_composer());
        assert!(!app.app_event_tx.daemon_updating(BackendId::new()));
        status.phase = UpdatePhase::Finished { installed };
        update.observe(&mut app, Some(status), epoch_ms());
        assert_eq!(
            update.progress(&mut app, Instant::now(), epoch_ms(), None, &mut candidate),
            Restart::Independent
        );
        assert!(!app.chat_widget.update_blocks_composer());
        assert_eq!(candidate.is_some(), !restart_cli);
    }
}

#[tokio::test]
async fn ag_coordinated_update_keeps_lock_when_polling_misses_daemon_cutover() {
    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let thread = codex_protocol::ThreadId::new();
    app.bind_test_backend(owner);
    app.configure_test_thread_quiet(thread);
    let sender = app.app_event_tx.clone();
    app.chat_widget
        .rebind_parked_view(&sender, owner.thread(thread));
    app.chat_widget.view_id().set_parked_key(None);

    let mut update = Update::new(&app, /*supports_restart*/ true);
    let mut status = UpdateCountdown {
        id: uuid::Uuid::new_v4(),
        version: "99.0.0+ag.1".into(),
        restart_cli: true,
        phase: UpdatePhase::Countdown {
            deadline_ms: epoch_ms() + COUNTDOWN_DURATION.as_millis() as u64,
        },
    };
    update.observe(&mut app, Some(status.clone()), epoch_ms());
    status.phase = UpdatePhase::Finished { installed: true };
    update.observe(&mut app, Some(status.clone()), epoch_ms());
    assert_eq!(
        update.progress(&mut app, Instant::now(), epoch_ms(), None, &mut None),
        Restart::Wait
    );
    assert!(app.chat_widget.update_blocks_composer());
    assert_eq!(
        update.progress(
            &mut app,
            Instant::now(),
            epoch_ms(),
            Some(status.version.as_str()),
            &mut None,
        ),
        Restart::Independent
    );
    assert!(!app.chat_widget.update_blocks_composer());
}
