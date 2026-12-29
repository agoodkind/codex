use super::*;
use crate::terminal_program_status::ProgramStatus;
use codex_config::types::ReasoningStatusMode;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_reasoning_status_modes_change_only_the_row_above_the_composer() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    handle_turn_started(&mut chat, "turn");
    chat.on_agent_reasoning_delta("Checking files".to_string());
    let frame = |chat: &ChatWidget| render_bottom_popup(chat, 80);
    let preview = frame(&chat);
    assert!(preview.contains("Checking files"), "{preview}");

    chat.local_settings.tui.reasoning.status = ReasoningStatusMode::Working;
    let working = frame(&chat);
    let working_height = chat.desired_height(80);
    assert!(working.contains("Working"), "{working}");
    assert!(working.contains("esc to interrupt"), "{working}");
    assert!(!working.contains("Checking files"), "{working}");

    chat.local_settings.tui.reasoning.status = ReasoningStatusMode::Hint;
    let hint = frame(&chat);
    assert_eq!(hint.lines().next(), Some("esc to stop"));

    chat.local_settings.tui.reasoning.status = ReasoningStatusMode::Hidden;
    let hidden = frame(&chat);
    assert!(!hidden.contains("Checking files"), "{hidden}");
    assert!(!hidden.contains("esc to stop"), "{hidden}");
    assert!(chat.desired_height(80) < working_height);
    assert_eq!(
        chat.session_status_detail(ProgramStatus::Working),
        Some("Checking files")
    );

    chat.on_stream_error("Reconnecting".into(), None);
    assert!(frame(&chat).contains("Reconnecting"));
    chat.restore_retry_status_header_if_present();
    assert_eq!(frame(&chat), hidden);
    chat.handle_key_event(KeyCode::Esc.into());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|event| matches!(event, AppEvent::CodexOp(Op::Interrupt)))
    );
}
