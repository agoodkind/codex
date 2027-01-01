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
async fn ag_queued_side_chat_fork_with_title_shows_continue_hint() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.set_side_conversation_active(/*active*/ true);

    let result = chat.submit_queued_slash_prompt(UserMessage::from("/fork Release notes").into());

    assert_matches!(result, QueueDrain::Continue);
    assert!(drain_insert_history(&mut events).iter().any(|lines| {
        lines_to_single_string(lines).contains("Use /continue to start a separate saved session.")
    }));
}

#[tokio::test]
async fn ag_up_restores_a_command_and_separate_draft_as_literal_text() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "/compact", TAB);
    type_text(&mut chat, "draft");
    chat.handle_key_event(UP);
    assert_eq!(chat.bottom_pane.composer_text(), "/compact\ndraft");
    assert!(chat.queued_user_message_texts().is_empty());

    chat.finish_closed_turn();
    chat.handle_key_event(ENTER);
    assert_eq!(submitted_text(&mut ops), "/compact\ndraft");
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

    chat.handle_key_event(SEND_NOW);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");

    assert_eq!(submitted_text(&mut ops), "steer\nfollow-up");
    assert_eq!(chat.queued_user_message_texts(), vec!["/compact"]);
    assert_eq!(chat.bottom_pane.composer_text(), "");
}

#[tokio::test]
async fn ag_send_now_sends_only_the_draft_and_keeps_queue_order() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "first", TAB);
    send(&mut chat, "second", TAB);
    type_text(&mut chat, "draft");
    chat.handle_key_event(SEND_NOW);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");
    assert_eq!(submitted_text(&mut ops), "draft");
    assert_eq!(chat.queued_user_message_texts(), ["first", "second"]);
    assert_no_submit_op(&mut ops);

    handle_turn_started(&mut chat, "turn-2");
    assert!(render_bottom_popup(&chat, 100).contains("enter steer"));
    handle_turn_completed(&mut chat, "turn-2", None);
    assert_eq!(submitted_text(&mut ops), "first");
    assert_eq!(chat.queued_user_message_texts(), ["second"]);
}

#[tokio::test]
async fn ag_send_now_preserves_unread_steers_and_queued_commands() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "unread", ENTER);
    assert_eq!(submitted_text(&mut ops), "unread");
    send(&mut chat, "/compact", TAB);
    send(&mut chat, "draft", SEND_NOW);
    next_interrupt_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-1");
    assert_eq!(submitted_text(&mut ops), "draft");
    assert_eq!(chat.queued_user_message_texts(), ["unread", "/compact"]);
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_send_now_submits_an_idle_draft() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    handle_turn_interrupted(&mut chat, "turn-1");
    send(&mut chat, "idle draft", SEND_NOW);
    assert_eq!(submitted_text(&mut ops), "idle draft");
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_esc_edits_only_the_last_follow_up_without_interrupting() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "first", TAB);
    send(&mut chat, "second\nline", TAB);
    chat.handle_key_event(ESC);
    assert_eq!(chat.bottom_pane.composer_text(), "second\nline");
    assert_eq!(chat.queued_user_message_texts(), ["first"]);
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_queue_keys_wait_for_delivery_confirmation() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "pending", TAB);
    chat.input_queue
        .queued_user_messages
        .back_mut()
        .unwrap()
        .delivery = MessageDelivery::Unconfirmed(Some("waiting".into()));
    chat.handle_key_event(ESC);
    chat.handle_key_event(ENTER);
    chat.handle_key_event(SEND_NOW);
    assert_eq!(chat.queued_user_message_texts(), ["pending"]);
    assert!(chat.composer_is_empty());
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_enter_with_a_draft_keeps_queued_follow_ups_separate() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "A", ENTER);
    assert_eq!(submitted_text(&mut ops), "A");
    send(&mut chat, "B", TAB);
    send(&mut chat, "C", TAB);
    send(&mut chat, "draft", ENTER);
    assert_eq!(submitted_text(&mut ops), "draft");
    assert_eq!(chat.queued_user_message_texts(), ["B", "C"]);
    assert_eq!(chat.input_queue.pending_steers.len(), 2);
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_empty_enter_retries_pending_steers_before_queued_messages() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "A", ENTER);
    assert_eq!(submitted_text(&mut ops), "A");
    send(&mut chat, "B", TAB);
    send(&mut chat, "C", TAB);
    let hints = render_bottom_popup(&chat, 100);
    assert!(hints.contains("enter to interrupt"));
    assert!(!hints.contains("enter steer"));

    chat.handle_key_event(ENTER);
    next_interrupt_op(&mut ops);
    assert_eq!(chat.queued_user_message_texts(), ["B", "C"]);
    assert_eq!(chat.input_queue.pending_steers.len(), 1);
    assert_no_submit_op(&mut ops);

    handle_turn_interrupted(&mut chat, "turn-1");
    assert_eq!(submitted_text(&mut ops), "A");
    assert_eq!(chat.queued_user_message_texts(), ["B", "C"]);

    handle_turn_started(&mut chat, "turn-2");
    chat.handle_key_event(ENTER);
    assert_eq!(submitted_text(&mut ops), "B\nC");
    assert!(chat.queued_user_message_texts().is_empty());
    assert_eq!(chat.input_queue.pending_steers.len(), 1);

    chat.handle_key_event(ENTER);
    next_interrupt_op(&mut ops);
    assert_no_submit_op(&mut ops);
    handle_turn_interrupted(&mut chat, "turn-2");
    assert_eq!(submitted_text(&mut ops), "B\nC");
    assert!(chat.queued_user_message_texts().is_empty());
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_acknowledged_steer_does_not_send_follow_ups_after_interrupt() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "A", ENTER);
    assert_eq!(submitted_text(&mut ops), "A");
    send(&mut chat, "B", TAB);
    send(&mut chat, "C", TAB);

    chat.handle_key_event(ENTER);
    next_interrupt_op(&mut ops);
    complete_user_message(&mut chat, "item-A", "A");
    handle_turn_interrupted(&mut chat, "turn-1");

    assert_eq!(chat.queued_user_message_texts(), ["B", "C"]);
    assert_no_submit_op(&mut ops);
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_repeated_empty_enter_does_not_interrupt() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "A", ENTER);
    assert_eq!(submitted_text(&mut ops), "A");
    send(&mut chat, "B", TAB);
    send(&mut chat, "C", TAB);

    let mut repeat = ENTER;
    repeat.kind = KeyEventKind::Repeat;
    chat.handle_key_event(repeat);

    assert_eq!(chat.queued_user_message_texts(), ["B", "C"]);
    assert_eq!(chat.input_queue.pending_steers.len(), 1);
    assert_no_interrupt(&mut ops);
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_empty_enter_steers_text_and_image_in_order() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "first\nline", TAB);
    let image = PathBuf::from("/tmp/queued.png");
    let label = "[Image #1]";
    chat.bottom_pane.set_composer_text(
        label.into(),
        vec![TextElement::new(
            (0..label.len()).into(),
            Some(label.into()),
        )],
        vec![image.clone()],
    );
    chat.handle_key_event(TAB);
    send(&mut chat, "last", TAB);
    chat.handle_key_event(ENTER);
    assert_eq!(chat.input_queue.pending_steers.len(), 1);
    let Op::UserTurn { items, .. } = next_submit_op(&mut ops) else {
        panic!("expected a user turn");
    };
    assert_eq!(items.len(), 2);
    assert_eq!(
        items[0],
        UserInput::LocalImage {
            path: image,
            detail: None
        }
    );
    let UserInput::Text {
        text,
        text_elements,
    } = &items[1]
    else {
        panic!("expected the queued text");
    };
    assert_eq!(text, "first\nline\n[Image #1]\nlast");
    assert_eq!(text_elements.len(), 1);
    assert!(chat.queued_user_message_texts().is_empty());
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_enter_steers_unsent_recovered_messages() {
    let (mut chat, _rx, mut ops) = running_chat().await;
    send(&mut chat, "later", TAB);
    chat.input_queue.recovered_queue = true;
    chat.refresh_pending_input_preview();
    assert!(render_bottom_popup(&chat, 100).contains("enter steer"));
    chat.handle_key_event(ENTER);
    assert_eq!(submitted_text(&mut ops), "later");
    assert_no_interrupt(&mut ops);
}

#[tokio::test]
async fn ag_explicit_send_drains_an_idle_recovered_queue() {
    for key in [ENTER, SEND_NOW] {
        let (mut chat, _rx, mut ops) = running_chat().await;
        send(&mut chat, "first", TAB);
        send(&mut chat, "second", TAB);
        chat.input_queue.recovered_queue = true;
        chat.finish_closed_turn();
        chat.handle_key_event(key);
        assert_eq!(submitted_text(&mut ops), "first\nsecond");
        assert!(chat.queued_user_message_texts().is_empty());
        assert_no_interrupt(&mut ops);
    }
}
