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
            [format!(
                "⟳ Conversation interrupted for {label} while Codex installed an update."
            )]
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
    assert_eq!(
        rows(&mut events),
        ["⟳ Conversation interrupted for 4 seconds while Codex installed an update."]
    );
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
        "⟳ Conversation interrupted for 1 minute 23 seconds while Codex installed an update."
    );
    assert_eq!(
        lines[0].style,
        ratatui::style::Style::default().fg(crate::style::accent_color())
    );
}
