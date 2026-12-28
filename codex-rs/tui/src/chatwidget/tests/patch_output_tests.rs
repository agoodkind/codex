use super::*;
use pretty_assertions::assert_eq;

fn patch_with_output(status: AppServerPatchApplyStatus) -> AppServerThreadItemPayload {
    let mut item = patch_item(status);
    let AppServerThreadItemPayload::FileChange { stdout, stderr, .. } = &mut item else {
        unreachable!()
    };
    *stdout = Some("Patch summary".to_string());
    *stderr = Some("Patch diagnostic".to_string());
    item
}

#[tokio::test]
async fn ag_completed_patch_updates_the_original_diff_once() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    drain_insert_history(&mut rx);
    chat.handle_server_notification(
        ServerNotification::ItemStarted(ItemStartedNotification::new(
            "thread".to_string(),
            "turn".to_string(),
            patch_item(AppServerPatchApplyStatus::InProgress),
            /*started_at_ms*/ 0,
        )),
        /*replay_kind*/ None,
    );
    let rows = take_history_cells(&mut rx);
    assert_eq!(rows.len(), 1);
    let diff = &rows[0];
    let preview = diff.compact_hyperlink_lines(/*width*/ 80);
    let item = patch_with_output(AppServerPatchApplyStatus::Completed);
    chat.handle_server_notification(
        ServerNotification::ItemCompleted(ItemCompletedNotification::new(
            "thread".to_string(),
            "turn".to_string(),
            item.clone(),
            /*started_at_ms*/ None,
            /*completed_at_ms*/ 0,
        )),
        /*replay_kind*/ None,
    );
    assert!(take_history_cells(&mut rx).is_empty());
    assert_eq!(preview, diff.compact_hyperlink_lines(/*width*/ 80));
    let lines = diff.expanded_hyperlink_lines(/*width*/ 80);
    let text = lines
        .iter()
        .map(|line| line.line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(text.contains("new sample"));
    assert_eq!(text.matches("Patch summary").count(), 1);
    assert_eq!(text.matches("Patch diagnostic").count(), 1);
    let projected = thread_items_to_transcript_cells(
        chat.thread_id,
        &chat.config.cwd,
        [item],
        RawReasoningVisibility::Hidden,
        Some(&chat.config),
    );
    assert_eq!(projected[0].expanded_hyperlink_lines(/*width*/ 80), lines);
}

#[tokio::test]
async fn ag_failed_patch_reveals_the_diagnostic_without_repeating_the_title() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    drain_insert_history(&mut rx);
    chat.replay_thread_item(
        patch_with_output(AppServerPatchApplyStatus::Failed),
        "turn".to_string(),
        ReplayKind::ThreadSnapshot,
    );
    let rows = take_history_cells(&mut rx);
    assert_eq!(rows.len(), 1);
    let details = rows[0]
        .tool_details(/*index*/ 0, /*width*/ 80, /*input*/ false)
        .unwrap();
    let lines = details
        .output
        .iter()
        .map(|line| line.line.to_string())
        .collect::<Vec<_>>();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("Patch summary"));
    assert!(lines[1].ends_with("Patch diagnostic"));
}
