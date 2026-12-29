use super::*;
use pretty_assertions::assert_eq;

fn reasoning(summary: &str) -> AppServerThreadItemPayload {
    AppServerThreadItemPayload::Reasoning {
        id: "reasoning".into(),
        summary: vec![summary.into()],
        content: vec!["Private detail".into()],
    }
}

#[tokio::test]
async fn ag_inline_reasoning_streams_once_and_retains_item_time() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(None).await;
    drain_insert_history(&mut rx);
    chat.local_settings.transcript_mode = crate::transcript_mode::TranscriptMode::Terminal;
    chat.config.show_raw_agent_reasoning = true;
    chat.handle_server_notification(
        ServerNotification::ItemStarted(ItemStartedNotification::new(
            "thread".into(),
            "turn".into(),
            reasoning(""),
            1000,
        )),
        None,
    );
    for delta in ["Checking ", "files."] {
        chat.handle_server_notification(
            ServerNotification::ReasoningSummaryTextDelta(ReasoningSummaryTextDeltaNotification {
                thread_id: "thread".into(),
                turn_id: "turn".into(),
                item_id: "reasoning".into(),
                delta: delta.into(),
                summary_index: 0,
            }),
            None,
        );
    }
    let live = lines_to_single_string(&chat.active_cell_transcript_lines(80).unwrap());
    assert!(live.contains("    Thinking\n    Checking files."));
    assert!(!live.contains("Private detail"));
    assert!(take_history_cells(&mut rx).is_empty());
    chat.handle_server_notification(
        ServerNotification::ItemCompleted(ItemCompletedNotification::new(
            "thread".into(),
            "turn".into(),
            reasoning("Checking files.\n\nDone."),
            None,
            13000,
        )),
        None,
    );
    let cells = take_history_cells(&mut rx);
    assert_eq!(cells.len(), 1);
    let lines = cells[0].display_lines(80);
    assert_eq!(
        lines_to_single_string(&lines).trim_end(),
        "    Thought for 12s\n    Checking files.\n    \n    Done."
    );
    let body = lines[1].spans.last().unwrap();
    assert!(
        body.style
            .add_modifier
            .contains(ratatui::style::Modifier::DIM)
    );
    assert!(
        !body
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::ITALIC)
    );
    assert!(
        !lines_to_single_string(&chat.active_cell_transcript_lines(80).unwrap_or_default())
            .contains("Checking")
    );
    let projected = crate::thread_transcript::thread_entries_to_transcript_cells(
        chat.thread_id,
        &chat.config.cwd,
        [ThreadItem::new(
            reasoning("Checking files.\n\nDone."),
            Some(1000),
            Some(13000),
        )],
        RawReasoningVisibility::Visible,
        Some(&chat.config),
    );
    assert_eq!(projected[0].display_lines(20), cells[0].display_lines(20));
}

#[tokio::test]
async fn ag_inline_reasoning_skips_hidden_and_empty_summaries() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(None).await;
    drain_insert_history(&mut rx);
    chat.config.show_raw_agent_reasoning = true;
    for (hide, summary) in [
        (true, "Hidden"),
        (false, ""),
        (false, "**Title**\n<!-- -->"),
    ] {
        chat.config.hide_agent_reasoning = hide;
        chat.replay_thread_item(
            reasoning(summary),
            "turn".into(),
            ReplayKind::ThreadSnapshot,
        );
        let cells = take_history_cells(&mut rx);
        assert_eq!(cells.len(), 1);
        for cell in cells {
            assert!(cell.display_lines(80).is_empty());
        }
    }
}
