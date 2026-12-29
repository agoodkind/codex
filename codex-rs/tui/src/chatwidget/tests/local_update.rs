use super::*;
use crate::app_server_session::LocalUpdateReceipts;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_local_update_retries_only_missing_steers_with_their_original_id() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    for id in ["accepted", "missing"] {
        chat.input_queue.pending_steers.push_back(PendingSteer {
            client_id: id.into(),
            admitted_turn_id: Some("old-turn".into()),
            ..pending_steer("/same literal prompt")
        });
    }
    chat.apply_external_edit("unrelated draft".into());
    let restart = chat.capture_restart_input(Vec::new()).unwrap().unwrap();
    let serialized = serde_json::to_vec(&restart).unwrap();

    let (mut resumed, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
    resumed.thread_id = chat.thread_id;
    resumed
        .restore_restart_input(serde_json::from_slice(&serialized).unwrap())
        .unwrap();
    assert_eq!(
        resumed.local_update_pending(),
        vec![
            ("accepted".into(), Some("old-turn".into())),
            ("missing".into(), Some("old-turn".into())),
        ]
    );
    assert!(!resumed.maybe_send_next_queued_input());
    let mut receipts = LocalUpdateReceipts::default();
    receipts.confirmed.insert("accepted".into());
    receipts.missing.insert("missing".into());
    resumed.apply_local_update_receipts(receipts);

    assert_matches!(next_submit_op(&mut ops), Op::UserTurn { client_user_message_id, items, .. }
        if client_user_message_id == "missing"
        && matches!(items.as_slice(), [UserInput::Text { text, .. }] if text == "/same literal prompt"));
    assert!(resumed.queued_user_message_texts().is_empty());
    assert_eq!(resumed.composer_text_with_pending(), "unrelated draft");
    assert!(!resumed.maybe_send_next_queued_input());
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_local_update_legacy_input_without_a_receipt_can_be_edited() {
    let (mut chat, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.remote_connection = Some(crate::status::remote_connection::RemoteConnectionStatus {
        address: "local".into(),
        version: None,
        is_local_daemon: true,
        is_managed_daemon: true,
    });
    chat.input_queue
        .queued_user_messages
        .push_back(QueuedUserMessage {
            delivery: MessageDelivery::Unconfirmed(None),
            ..UserMessage::from("review this").into()
        });
    chat.mark_update_receipts();
    assert!(chat.local_update_pending().is_empty());
    assert!(!chat.maybe_send_next_queued_input());
    chat.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(chat.composer_text_with_pending(), "review this");
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_local_update_ambiguous_delivery_remains_editable_without_resending() {
    for code in [KeyCode::Esc, KeyCode::Up] {
        let (mut chat, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.input_queue
            .queued_user_messages
            .push_back(QueuedUserMessage {
                delivery: MessageDelivery::HeldSteer {
                    client_id: "missing-receipt".into(),
                    turn_id: "original".into(),
                },
                ..UserMessage::from("check the result").into()
            });
        chat.mark_update_receipts();
        chat.apply_local_update_receipts(LocalUpdateReceipts::default());
        chat.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(chat.queued_user_message_texts(), ["check the result"]);
        chat.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(chat.composer_text_with_pending(), "check the result");
        assert!(chat.queued_user_message_texts().is_empty());
        assert_no_submit_op(&mut ops);
    }
}

#[tokio::test]
async fn ag_local_update_keeps_followups_ordered_and_does_not_retry_ambiguous_input() {
    let (mut chat, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.input_queue.user_turn_pending_start = true;
    chat.input_queue.pending_user_message_client_id = Some("first".into());
    chat.safety_buffering_prompt = Some("already submitted".into());
    chat.input_queue
        .queued_user_messages
        .push_back(UserMessage::from("second").into());
    let mut input = chat.capture_thread_input_state().unwrap();
    input.reconnect_pending = true;
    chat.restore_reconnected_input(Some(input), &[]);
    assert_eq!(chat.local_update_pending(), vec![("first".into(), None)]);
    chat.apply_local_update_receipts(LocalUpdateReceipts::default());
    assert_eq!(
        chat.queued_user_message_texts(),
        vec!["already submitted", "second"]
    );
    assert_no_submit_op(&mut ops);

    let mut receipts = LocalUpdateReceipts::default();
    receipts.confirmed.insert("first".into());
    chat.apply_local_update_receipts(receipts);
    assert_matches!(next_submit_op(&mut ops), Op::UserTurn { items, .. }
        if matches!(items.as_slice(), [UserInput::Text { text, .. }] if text == "second"));
    assert_no_submit_op(&mut ops);
}

#[tokio::test]
async fn ag_local_update_steers_only_the_verified_continuation_and_keeps_tab_queued() {
    for active in ["replacement", "unrelated"] {
        let (mut chat, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
        chat.thread_id = Some(ThreadId::new());
        chat.input_queue.pending_steers.push_back(PendingSteer {
            admitted_turn_id: Some("interrupted".into()),
            ..pending_steer("steer")
        });
        chat.input_queue
            .queued_user_messages
            .push_back(UserMessage::from("later").into());
        let mut input = chat.capture_thread_input_state().unwrap();
        input.reconnect_pending = true;
        chat.restore_reconnected_input(Some(input), &[]);
        handle_turn_started(&mut chat, active);
        let mut receipts = LocalUpdateReceipts::default();
        receipts.missing.insert("test-submission".into());
        receipts
            .continuations
            .insert("test-submission".into(), "replacement".into());
        chat.apply_local_update_receipts(receipts);
        if active == "replacement" {
            assert_matches!(next_submit_op(&mut ops), Op::UserTurn {
                client_user_message_id, handoff: Some(crate::app_command::HandoffInput::Steer(turn)), ..
            } if client_user_message_id == "test-submission" && turn == "replacement");
            assert_eq!(chat.queued_user_message_texts(), vec!["later"]);
        } else {
            assert_eq!(chat.queued_user_message_texts(), vec!["steer", "later"]);
        }
        assert_no_submit_op(&mut ops);
    }
}

#[tokio::test]
async fn ag_local_update_skips_live_dispatch_and_canceled_recovery() {
    let (mut chat, _events, mut ops) = make_chatwidget_manual(/*model_override*/ None).await;
    chat.thread_id = Some(ThreadId::new());
    let receipt = crate::chatwidget::user_messages::DispatchReceipt::default();
    receipt.set(Some("live".into())).unwrap();
    chat.input_queue
        .queued_user_messages
        .push_back(QueuedUserMessage {
            delivery: MessageDelivery::AwaitingDispatch(receipt),
            ..UserMessage::from("live").into()
        });
    chat.mark_update_receipts();
    assert!(chat.local_update_pending().is_empty());
    chat.input_queue.queued_user_messages.clear();

    chat.input_queue
        .queued_user_messages
        .push_back(QueuedUserMessage {
            delivery: MessageDelivery::Unconfirmed(Some("stale".into())),
            ..UserMessage::from("removed").into()
        });
    chat.mark_update_receipts();
    chat.input_queue.queued_user_messages.clear();
    let mut receipts = LocalUpdateReceipts::default();
    receipts.missing.insert("stale".into());
    chat.apply_local_update_receipts(receipts);
    assert_no_submit_op(&mut ops);
}
