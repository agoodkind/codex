//! [ag] The daemon reports update interruptions through both notifications and history.

use super::*;
use codex_app_server_protocol::ServerNotification;
use codex_app_server_protocol::TurnCompletedNotification;
use codex_app_server_transport::daemon_recovery::upgrade_interruption_message;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::UnboundedReceiver;

fn rows(events: &mut UnboundedReceiver<AppEvent>) -> Vec<String> {
    let mut rows = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::InsertHistoryCell(cell) = event {
            rows.extend(cell.display_lines(100).iter().map(ToString::to_string));
        }
    }
    rows
}

fn interrupted(id: &str, elapsed_ms: u64) -> Turn {
    let mut stopped = turn(id, TurnStatus::Interrupted, &[]);
    stopped.error = Some(
        serde_json::from_value(serde_json::json!({
            "message": upgrade_interruption_message(elapsed_ms)
        }))
        .expect("valid update interruption"),
    );
    stopped
}

#[tokio::test]
async fn ag_daemon_reconnect_keeps_the_open_chat_until_replay() -> color_eyre::Result<()> {
    use crate::app::tests::make_test_app_with_channels;
    use crate::app::tests::test_thread_session;
    let (mut app, mut events, _) = make_test_app_with_channels().await;
    let thread = ThreadId::new();
    let session = test_thread_session(thread, app.config.cwd.to_path_buf());
    app.configure_test_session_quiet(session.clone());
    let mut server =
        crate::start_embedded_app_server_for_picker(app.chat_widget.config_ref()).await?;
    app.app_server_target = crate::AppServerTarget::LocalDaemon {
        endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
        allow_embedded_fallback: false,
    };
    app.reconnect.offline = true;
    let mut tui = crate::tui::test_support::make_test_tui()?;
    tui.set_owned_screen(true)?;
    app.chat_widget.apply_external_edit("Visible draft".into());
    let size = tui.prepare_draw_size()?;
    app.render_chat_widget_frame(&mut tui, size)?;
    let visible = tui.terminal.previous_buffer().clone();
    let channel = crate::app::ThreadEventChannel::new_with_session(
        crate::app::THREAD_EVENT_CHANNEL_CAPACITY,
        session,
        vec![interrupted("current", 4_000)],
    );
    let snapshot = channel.store.lock().await.snapshot();
    app.threads.thread_event_channels.insert(thread, channel);
    app.render_thread_snapshot(&mut tui, &mut server, thread, snapshot, false)
        .await?;
    assert_eq!(tui.terminal.previous_buffer(), &visible);
    while let Ok(event) = events.try_recv() {
        if matches!(
            event,
            AppEvent::ResetTranscriptForThreadSwitchPreservingScreen
        ) {
            return Ok(());
        }
    }
    panic!("The reconnect did not preserve the open chat.");
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
#[test]
fn ag_restart_defers_only_the_reconnecting_turn_until_completion() {
    use crate::history_cell::HistoryCell;
    use crate::history_cell::InterruptionNotice;
    let id = ThreadId::new();
    let notice = InterruptionNotice::update(&interrupted("current", 4_000)).unwrap();
    let prior = InterruptionNotice::update(&interrupted("previous", 1_000)).unwrap();
    crate::fork_update::remember_reconnecting_turns(&[(id, "current".to_owned())].into());
    crate::fork_update::defer_completion(true);
    assert!(notice.display_lines(90).is_empty());
    assert_eq!(
        prior.display_lines(90)[0].to_string(),
        "✓ Codex updated (took 1 second)."
    );
    crate::fork_update::defer_completion(false);
    assert_eq!(
        notice.display_lines(90)[0].to_string(),
        "✓ Codex updated (took 4 seconds)."
    );
    assert_eq!(
        InterruptionNotice::updated().display_lines(90)[0].to_string(),
        "✓ Codex updated."
    );
}

#[tokio::test]
async fn ag_update_interruption_shows_elapsed_time_once_across_live_and_replay() {
    let (mut app, mut events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.bind_thread_view(Some(thread_id));
    for (elapsed_ms, label) in [
        (430, "less than a second"),
        (1_000, "1 second"),
        (4_000, "4 seconds"),
        (60_000, "1 minute"),
        (83_000, "1 minute 23 seconds"),
        (121_000, "2 minutes 1 second"),
    ] {
        let turn = interrupted(&elapsed_ms.to_string(), elapsed_ms);
        app.chat_widget.handle_server_notification(
            ServerNotification::TurnCompleted(TurnCompletedNotification {
                thread_id: thread_id.to_string(),
                turn: turn.clone(),
            }),
            /*replay_kind*/ None,
        );
        assert_eq!(
            rows(&mut events),
            [format!("✓ Codex updated (took {label}).")]
        );
        app.chat_widget
            .replay_thread_turns(vec![turn], ReplayKind::ThreadSnapshot);
        assert!(rows(&mut events).is_empty());
    }
}

#[tokio::test]
async fn ag_update_interruption_survives_history_reload_and_overlapping_pages() {
    let (mut app, mut events, _) = crate::app::tests::make_test_app_with_channels().await;
    let thread_id = ThreadId::new();
    app.bind_thread_view(Some(thread_id));
    let recent = interrupted("recent", 4_000);
    app.chat_widget
        .replay_thread_turns(vec![recent.clone()], ReplayKind::ResumeInitialMessages);
    assert_eq!(rows(&mut events), ["✓ Codex updated (took 4 seconds)."]);
    let cwd = app.config.cwd.clone();
    let (older, _) = app.project_older_history_cells(
        Vec::new(),
        &[interrupted("earlier", 83_000), recent],
        &HashSet::new(),
        thread_id,
        &cwd,
        RawReasoningVisibility::Hidden,
        /*relocate_split_images*/ false,
        /*preloaded*/ true,
    );
    assert_eq!(older.len(), 1);
    let lines = older[0].display_lines(100);
    assert_eq!(
        lines[0].to_string(),
        "✓ Codex updated (took 1 minute 23 seconds)."
    );
    assert_eq!(
        lines[0].style,
        ratatui::style::Style::default().fg(ratatui::style::Color::Green)
    );
}
