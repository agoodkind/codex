use super::*;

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
