use super::*;
use crate::app::tests::make_test_app_with_channels;
use crate::app::tests::test_thread_session;
use crate::app_event::AppEvent;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;

fn errors(events: &mut mpsc::UnboundedReceiver<AppEvent>) -> String {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| {
            if let AppEvent::InsertHistoryCell(cell) = event {
                return Some(
                    cell.display_lines(120)
                        .into_iter()
                        .map(|line| line.to_string())
                        .collect::<String>(),
                );
            }
            None
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn ag_update_controls_cancel_or_retry_without_editing_the_draft() {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.config.check_for_update_on_startup = false;
    app.app_server_target = AppServerTarget::Embedded;
    app.chat_widget.apply_external_edit("draft".into());
    let mut updates = Updates::new(&app);
    updates.countdown = Some(Countdown::start("automatic".into(), Instant::now()));
    updates.open_window(&mut app);
    assert!(updates.control_input(&mut app, &TuiEvent::Key(KeyCode::Esc.into())));
    assert!(updates.cancel_until.is_some());
    assert!(updates.control_input(
        &mut app,
        &TuiEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::CONTROL))
    ));
    assert!(updates.update(&mut app, false, true, true, None).is_none());
    assert_eq!(app.chat_widget.composer_draft_snapshot().text, "draft");
    assert!(!app.chat_widget.update_card_visible());
    updates.open_window(&mut app);
    assert!(updates.control_input(&mut app, &TuiEvent::Key(KeyCode::Char('r').into())));
    assert!(errors(&mut events).contains("requires a connection to the local Codex daemon"));
    let start = Instant::now();
    updates.open_window(&mut app);
    updates.tick().await;
    assert_eq!(start.elapsed(), std::time::Duration::from_secs(3));
    assert!(updates.finish_window(&app));
}

#[tokio::test]
async fn ag_restart_requires_a_local_daemon() {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    app.config.check_for_update_on_startup = false;
    let mut updates = Updates::new(&app);
    for target in [
        AppServerTarget::Embedded,
        AppServerTarget::Remote {
            endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        },
    ] {
        app.app_server_target = target;
        updates.request(&mut app);
        assert!(errors(&mut events).contains("requires a connection to the local Codex daemon"));
        assert!(updates.update(&mut app, false, true, true, None).is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn ag_manual_restart_keeps_the_draft_after_failure_and_skips_the_countdown()
-> anyhow::Result<()> {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let home = tempfile::tempdir()?;
    let file = home.path().join("saved");
    std::fs::write(&file, b"saved")?;
    let thread = ThreadId::new();
    let mut session = test_thread_session(thread, home.path().to_owned());
    session.rollout_path = Some(file);
    app.configure_test_session_quiet(session.clone());
    app.config.check_for_update_on_startup = false;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    let mut updates = Updates::new(&app);
    app.chat_widget.apply_external_edit("unsent draft".into());
    updates.prepare_manual(&mut app, || anyhow::bail!("invalid package"));
    updates.tick().await;
    assert!(updates.update(&mut app, false, true, true, None).is_none());
    assert!(errors(&mut events).contains("invalid package"));
    assert_eq!(
        app.chat_widget.composer_draft_snapshot().text,
        "unsent draft"
    );
    for automatic in [false, true] {
        let mut updates = Updates::new(&app);
        if automatic {
            updates.countdown = Some(Countdown::start("automatic".into(), Instant::now()));
        }
        updates.prepare_manual(&mut app, || Ok("installed".into()));
        updates.prepare_manual(&mut app, || anyhow::bail!("duplicate request"));
        updates.tick().await;
        assert!(updates.update(&mut app, false, false, true, None).is_none());
        let restart = updates
            .update(&mut app, false, true, true, None)
            .expect("immediate restart");
        let envelope = serde_json::to_value(&restart)?;
        let request: Restart = serde_json::from_value(envelope.clone())?;
        assert_eq!(request.kind, RestartKind::Manual);
        assert_eq!(envelope["candidate"], "installed");
        assert_eq!(envelope["thread"], thread.to_string());
        let saved: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
        let (mut resumed, _events, _ops) = make_test_app_with_channels().await;
        resumed.configure_test_session_quiet(session.clone());
        resumed.config.check_for_update_on_startup = false;
        resumed.app_server_target = app.app_server_target.clone();
        resumed.chat_widget.restore_restart_input(saved.input)?;
        app = resumed;
        assert_eq!(
            app.chat_widget.composer_draft_snapshot().text,
            "unsent draft"
        );
    }
    Ok(())
}
