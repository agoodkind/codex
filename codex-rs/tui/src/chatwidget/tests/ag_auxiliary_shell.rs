use super::*;
use crate::chatwidget::ReplayKind;

#[tokio::test]
async fn ag_enter_steers_during_an_auxiliary_shell_command_after_replay() {
    let (mut chat, _events, mut operations) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    handle_turn_started(&mut chat, "turn-1");
    chat.replay_thread_item(
        AppServerThreadItemPayload::UserMessage {
            id: "user-message".to_string(),
            client_id: None,
            content: vec![UserInput::Text {
                text: "Initial request".to_string(),
                text_elements: Vec::new(),
            }],
        },
        "turn-1".to_string(),
        ReplayKind::ThreadSnapshot,
    );
    begin_exec_with_source(
        &mut chat,
        "user-shell-sleep",
        "sleep 10",
        ExecCommandSource::UserShell,
    );

    chat.bottom_pane
        .set_composer_text("correction".into(), vec![], vec![]);
    chat.handle_key_event(KeyCode::Enter.into());
    let Op::UserTurn { items, .. } = next_submit_op(&mut operations) else {
        panic!("expected a steer during the active turn");
    };
    assert!(matches!(items.as_slice(), [UserInput::Text { text, .. }] if text == "correction"));
    assert!(chat.queued_user_message_texts().is_empty());
}
