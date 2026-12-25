//! [ag] Take back or send the messages that wait behind a running turn.

use super::*;
use pretty_assertions::assert_eq;

const UP: KeyEvent = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
const ESC: KeyEvent = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
const ENTER: KeyEvent = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
const TAB: KeyEvent = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
const SEND_NOW: KeyEvent = KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL);

type Events = tokio::sync::mpsc::UnboundedReceiver<AppEvent>;
type Ops = tokio::sync::mpsc::UnboundedReceiver<Op>;

async fn running_chat() -> (ChatWidget, Events, Ops) {
    let (mut chat, rx, ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    handle_turn_started(&mut chat, "turn-1");
    (chat, rx, ops)
}

fn type_text(chat: &mut ChatWidget, text: &str) {
    chat.bottom_pane
        .set_composer_text(text.to_string(), Vec::new(), Vec::new());
}

fn send(chat: &mut ChatWidget, text: &str, key: KeyEvent) {
    type_text(chat, text);
    chat.handle_key_event(key);
}

fn submitted_text(ops: &mut Ops) -> String {
    let Op::UserTurn { items, .. } = next_submit_op(ops) else {
        unreachable!("next_submit_op returns a user turn");
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            UserInput::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn withdrawal(rx: &mut Events) -> Option<Vec<String>> {
    std::iter::from_fn(|| rx.try_recv().ok()).find_map(|event| match event {
        AppEvent::WithdrawSteers {
            turn_id,
            client_ids,
            ..
        } => {
            assert_eq!(turn_id, "turn-1");
            Some(client_ids)
        }
        _ => None,
    })
}

fn assert_no_interrupt(ops: &mut Ops) {
    while let Ok(op) = ops.try_recv() {
        assert!(!matches!(op, Op::Interrupt), "the turn was interrupted");
    }
}

#[tokio::test]
async fn ag_up_takes_back_waiting_messages_without_stopping_the_turn() {
    let (mut chat, mut rx, mut ops) = running_chat().await;
    send(&mut chat, "steer", ENTER);
    send(&mut chat, "first follow-up", TAB);
    send(&mut chat, "/compact", TAB);
    type_text(&mut chat, "draft");

    chat.handle_key_event(UP);

    assert_eq!(
        chat.bottom_pane.composer_text(),
        "first follow-up\n/compact\ndraft"
    );
    assert!(chat.input_queue.queued_user_messages.is_empty());
    let ids = withdrawal(&mut rx).expect("a withdrawal request");
    assert_eq!(ids.len(), 1);
    assert_eq!(chat.input_queue.pending_steers.len(), 1);

    chat.finish_steer_withdrawal(&ids, Ok(ids.clone()));

    assert_eq!(
        chat.bottom_pane.composer_text(),
        "steer\nfirst follow-up\n/compact\ndraft"
    );
    assert!(chat.input_queue.pending_steers.is_empty());
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_steers_stay_listed_unless_the_server_returns_them() {
    for result in [
        Ok(Vec::new()),
        Err(color_eyre::eyre::eyre!("unknown method")),
    ] {
        let (mut chat, mut rx, mut ops) = running_chat().await;
        send(&mut chat, "steer", ENTER);

        chat.handle_key_event(UP);
        let ids = withdrawal(&mut rx).expect("a withdrawal request");
        chat.finish_steer_withdrawal(&ids, result);

        assert_eq!(chat.bottom_pane.composer_text(), "");
        assert_eq!(chat.input_queue.pending_steers.len(), 1);
        assert_no_interrupt(&mut ops);
    }
}

#[tokio::test]
async fn ag_up_keeps_its_normal_behavior_when_it_cannot_take_back_messages() {
    let (mut chat, mut rx, _ops) = running_chat().await;
    send(&mut chat, "steer", ENTER);
    chat.input_queue.pending_steers.clear();
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "steer");
    assert_eq!(withdrawal(&mut rx), None);

    // Up moves within a draft before it takes back messages.
    send(&mut chat, "follow-up", TAB);
    type_text(&mut chat, "one\ntwo");
    chat.bottom_pane.set_composer_cursor("one\ntwo".len());
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "one\ntwo");
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "follow-up\none\ntwo");
}

#[tokio::test]
async fn ag_up_takes_back_a_shell_command_only_when_nothing_else_waits() {
    let (mut chat, _rx, _ops) = running_chat().await;
    send(&mut chat, "follow-up", TAB);
    send(&mut chat, "!ls", TAB);
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "follow-up");
    assert_eq!(chat.queued_user_message_texts(), vec!["!ls"]);

    type_text(&mut chat, "");
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "!ls");
    assert!(chat.input_queue.queued_user_messages.is_empty());
}

#[tokio::test]
async fn ag_esc_sends_follow_ups_in_order_and_keeps_the_draft() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "first", TAB);
    send(&mut chat, "second", TAB);
    type_text(&mut chat, "draft");

    chat.handle_key_event(ESC);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");

    assert_eq!(submitted_text(&mut ops), "first");
    assert_eq!(chat.queued_user_message_texts(), vec!["second"]);
    assert_eq!(chat.bottom_pane.composer_text(), "draft");
}

#[tokio::test]
async fn ag_ctrl_c_restores_follow_ups_without_sending_them() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "first", TAB);
    send(&mut chat, "second", TAB);

    chat.handle_key_event(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");

    assert_eq!(chat.bottom_pane.composer_text(), "first\nsecond");
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_send_now_combines_messages_up_to_the_first_command() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "steer", ENTER);
    assert_eq!(submitted_text(&mut ops), "steer");
    send(&mut chat, "follow-up", TAB);
    send(&mut chat, "/compact", TAB);
    type_text(&mut chat, "draft");

    chat.handle_key_event(SEND_NOW);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");

    assert_eq!(submitted_text(&mut ops), "steer\nfollow-up");
    assert_eq!(chat.queued_user_message_texts(), vec!["/compact", "draft"]);
    assert_eq!(chat.bottom_pane.composer_text(), "");
}

#[tokio::test]
async fn ag_send_now_includes_the_draft_and_submits_it_when_idle() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "follow-up", TAB);
    type_text(&mut chat, "draft");
    chat.handle_key_event(SEND_NOW);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");
    assert_eq!(submitted_text(&mut ops), "follow-up\ndraft");
    assert!(chat.input_queue.queued_user_messages.is_empty());

    handle_turn_started(&mut chat, "turn-2");
    handle_turn_interrupted(&mut chat, "turn-2");
    send(&mut chat, "idle draft", SEND_NOW);
    assert_eq!(submitted_text(&mut ops), "idle draft");
    assert_no_interrupt(&mut ops);
}
