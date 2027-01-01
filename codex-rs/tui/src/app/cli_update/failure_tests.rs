use super::*;
use codex_app_server_protocol::TurnStatus;
use codex_app_server_transport::daemon_recovery::upgrade_interruption_message;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;

#[tokio::test(start_paused = true)]
async fn ag_restart_snapshot_failure_replaces_deferred_daemon_notice() -> anyhow::Result<()> {
    use crate::history_cell::InterruptionNotice;
    use std::os::unix::ffi::OsStringExt;

    let (mut app, _events, _ops) = crate::app::tests::make_test_app_with_channels().await;
    let id = ThreadId::new();
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("saved");
    std::fs::write(&file, b"saved")?;
    let mut session = crate::app::tests::test_thread_session(id, temp.path().to_owned());
    session.rollout_path = Some(file);
    app.configure_test_session_quiet(session);
    app.chat_widget
        .apply_external_edit("Keep this draft".into());
    app.config.check_for_update_on_startup = false;
    app.app_server_target = AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    let mut updates = Updates::new(&app);
    let frames = app.chat_widget.frame_requester();
    crate::fork_update::remember_reconnecting_turns(&[(id, "current".to_owned())].into());
    crate::fork_update::defer_completion(true);
    let mut turn = crate::app::tests::test_turn("current", TurnStatus::Interrupted, vec![]);
    turn.error = Some(serde_json::from_value(serde_json::json!({
        "message": upgrade_interruption_message(4000)
    }))?);
    let notice = || InterruptionNotice::update(&turn).unwrap();
    crate::fork_update::show_daemon_completion(notice(), &frames);
    // A non-UTF-8 executable path makes the real restart envelope fail JSON serialization.
    let path = std::ffi::OsString::from_vec(vec![0xff]);
    updates.countdown = Some(Countdown::start(path.into(), Instant::now()));
    assert!(updates.update(&mut app, false, true, false, None).is_none());
    crate::fork_update::show_daemon_completion(notice(), &frames);
    let line = crate::fork_update::activity(&frames).unwrap();
    assert_eq!(
        line.to_string(),
        format!(
            "Codex could not save input for restart. This terminal still runs {}.",
            codex_build_info::runtime_version()
        )
    );
    assert_eq!(
        app.chat_widget.composer_draft_snapshot().text,
        "Keep this draft"
    );
    Ok(())
}
