use super::*;

#[test]
fn ag_withdrawal_keeps_other_turns_and_non_user_inputs() {
    let ids = ["requested".to_string()];
    assert!(Withdrawal::for_turn("b", "a", &ids).is_none());
    let Some(request) = Withdrawal::for_turn("a", "a", &ids) else {
        panic!("the active turn should accept the withdrawal");
    };
    assert!(request.matches(true, &ids[0]));
    assert!(!request.matches(false, &ids[0]));
    assert!(!request.matches(true, "other"));
    assert_eq!(
        after_withdrawal(false, || unreachable!(), true),
        AfterWithdrawal::Keep
    );
    assert_eq!(
        after_withdrawal(true, || true, false),
        AfterWithdrawal::Keep
    );
    assert_eq!(
        after_withdrawal(true, || false, false),
        AfterWithdrawal::ClearSteer
    );
    assert_eq!(
        after_withdrawal(true, || false, true),
        AfterWithdrawal::ClearSteerAndActivity
    );
}

#[test]
fn ag_recovery_receipt_matches_the_interrupted_turn() {
    let pending = [("steer".to_owned(), Some("previous".to_owned()))];
    let mut history = Queue::new(&pending).history(ThreadState::Active);
    let client_turn_id = recovery_client_turn_id(Some("daemon_recovery"), "previous");
    assert_eq!(client_turn_id.as_deref(), Some("daemon_recovery:previous"));
    history.record(
        Turn {
            id: "current".into(),
            root_turn_id: Some("root".into()),
            client_turn_id,
            state: TurnState::Running,
        },
        std::iter::empty(),
    );
    history.record(
        Turn {
            id: "previous".into(),
            root_turn_id: Some("root".into()),
            client_turn_id: None,
            state: TurnState::InterruptedByUpdate,
        },
        std::iter::empty(),
    );
    let receipts = history.finish();
    assert_eq!(receipts.continuations["steer"], "current");
    assert!(receipts.missing.contains("steer"));
}

#[test]
fn ag_other_continuations_do_not_claim_a_recovery_id() {
    assert_eq!(recovery_client_turn_id(None, "previous"), None);
    assert_eq!(recovery_client_turn_id(Some("realtime"), "previous"), None);
}

#[test]
fn ag_missing_start_needs_complete_unambiguous_history() {
    let pending = [("start".to_owned(), None)];
    let mut history = Queue::new(&pending).history(ThreadState::Idle);
    assert!(history.needs_more());
    let old = Turn {
        id: "old".into(),
        root_turn_id: None,
        client_turn_id: None,
        state: TurnState::Other,
    };
    history.record(old, [None].into_iter());
    let receipts = history.finish();
    assert!(receipts.missing.is_empty());
    assert!(!receipts.should_retry());
}

#[test]
fn ag_confirmed_queue_item_allows_progress_while_other_messages_wait() {
    let pending = [("queued".to_owned(), None), ("pending".to_owned(), None)];
    let mut queue = Queue::new(&pending);
    queue.record("queued".into());
    let receipts = queue.history(ThreadState::Active).finish();
    assert!(receipts.retry_later);
    assert!(receipts.confirmed.contains("queued"));
    assert!(!receipts.should_retry());
}

#[test]
fn ag_receipts_require_distinct_pages_until_delivery_is_known() {
    let pending = [("start".to_owned(), None)];
    let mut queue = Queue::new(&pending);
    let cursor = Some("next".to_owned());
    assert_eq!(queue.next_page(cursor.clone()), Ok(cursor.clone()));
    assert!(queue.next_page(cursor.clone()).is_err());
    assert!(queue.next_page(Some(String::new())).is_err());

    let mut history = queue.history(ThreadState::Idle);
    assert_eq!(history.next_page(cursor.clone()), Ok(cursor.clone()));
    assert!(history.next_page(cursor.clone()).is_err());
    history.record(
        Turn {
            id: "old".into(),
            root_turn_id: None,
            client_turn_id: None,
            state: TurnState::Other,
        },
        [Some("start".into())].into_iter(),
    );
    assert_eq!(history.next_page(cursor), Ok(None));
    let receipts = history.finish();
    assert!(receipts.confirmed.contains("start"));
    assert!(receipts.missing.is_empty());
}
