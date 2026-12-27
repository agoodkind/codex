//! [ag] Exercise the macOS CLI restart while the daemon transfers an idle chat.

use super::*;
use pretty_assertions::assert_eq;

#[tokio::test(start_paused = true)]
async fn ag_cli_restart_waits_for_daemon_handoff_and_keeps_edits() -> anyhow::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;

    let (mut app, _events, _ops) = make_test_app_with_channels().await;
    app.config.check_for_update_on_startup = false;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    let home = app.config.codex_home.to_path_buf();
    let daemon = home.join("app-server-daemon");
    std::fs::create_dir_all(&daemon)?;
    let journal = daemon.join("daemon.handoff.json");
    std::fs::write(&journal, b"{}")?;
    let mut session = test_thread_session(codex_protocol::ThreadId::new(), home.clone());
    let saved = home.join("saved");
    std::fs::write(&saved, b"saved")?;
    session.rollout_path = Some(saved);
    app.configure_test_session_quiet(session.clone());
    let mut updates = Updates::new(&app);
    let candidate = home.join("packages/agoodkind/current/bin/codex");
    updates.countdown = Some(Countdown::start(candidate.clone(), Instant::now()));
    app.chat_widget.apply_external_edit("draft".into());
    assert!(updates.update(&mut app, false, true, false, None).is_none());
    app.chat_widget
        .apply_external_edit("edited while waiting".into());
    std::fs::rename(&journal, daemon.join("daemon.handoff.last.json"))?;
    updates.tick().await;
    let restart = updates.update(&mut app, false, true, false, None).unwrap();
    let envelope = serde_json::to_value(restart)?;
    assert_eq!(envelope["candidate"], serde_json::to_value(candidate)?);
    let saved: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
    let (mut resumed, _events, _ops) = make_test_app_with_channels().await;
    resumed.configure_test_session_quiet(session);
    resumed.chat_widget.restore_restart_input(saved.input)?;
    assert_eq!(
        resumed.chat_widget.composer_text_with_pending(),
        "edited while waiting"
    );
    Ok(())
}
