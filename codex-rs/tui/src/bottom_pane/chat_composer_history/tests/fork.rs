use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_navigation_recalls_only_the_current_conversation() {
    let (tx, mut rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx);
    let mut history = ChatComposerHistory::new();
    let thread_id = test_thread_id();
    let entry = |text: &str| HistoryEntry::new(text.to_string());
    // Offsets 0, 2, and 4 belong to another conversation.
    history.set_metadata(thread_id, /*log_id*/ 1, /*entry_count*/ 5);
    history.record_local_submission(entry("latest"));

    assert!(history.should_handle_navigation("", /*cursor*/ 0));
    assert_eq!(history.navigate_up(&tx), Some(entry("latest")));
    assert!(rx.try_recv().is_err());
    // A repeated key press does not request the entries again.
    assert_eq!(history.navigate_up(&tx), None);
    assert_eq!(history.navigate_up(&tx), None);
    let AppEvent::LookupThreadMessageHistory {
        thread_id: owner,
        log_id,
    } = rx.try_recv().expect("expected a conversation lookup")
    else {
        panic!("unexpected event variant");
    };
    assert_eq!((owner, log_id), (thread_id, 1));
    assert!(rx.try_recv().is_err());

    // A response for another conversation has the same log ID.
    let foreign = Some(vec![(4, "foreign".to_string())]);
    assert_eq!(
        history.on_thread_entries_response(ThreadId::new(), log_id, foreign, &tx),
        HistoryEntryResponse::Ignored
    );
    let entries = Some(vec![
        (1, "oldest".to_string()),
        (3, "older".to_string()),
        // Codex appended this row after the composer recorded the entry count.
        (5, "latest".to_string()),
    ]);
    assert_eq!(
        history.on_thread_entries_response(thread_id, log_id, entries, &tx),
        HistoryEntryResponse::Found(entry("older"))
    );
    assert_eq!(history.navigate_up(&tx), Some(entry("oldest")));
    // The oldest prompt stays selected although another conversation has an older one.
    assert_eq!(history.navigate_up(&tx), None);
    assert!(history.should_handle_navigation("oldest", /*cursor*/ 0));
    for expected in ["older", "latest", ""] {
        assert_eq!(history.navigate_down(&tx), Some(entry(expected)));
    }
}

#[test]
fn ag_search_requests_a_foreign_newest_row_once() {
    let (tx, mut rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx);
    let mut history = ChatComposerHistory::new();
    history.set_metadata(test_thread_id(), /*log_id*/ 1, /*entry_count*/ 1);
    let search = |history: &mut ChatComposerHistory, query: &str| {
        history.search(
            query,
            HistorySearchDirection::Older,
            /*restart*/ true,
            &tx,
        )
    };

    assert_eq!(search(&mut history, "a"), HistorySearchResult::Pending);
    assert!(rx.try_recv().is_ok());
    assert_eq!(
        history.on_entry_response(
            /*log_id*/ 1, /*offset*/ 0, /*entry*/ None, &tx
        ),
        HistoryEntryResponse::Search(HistorySearchResult::NotFound)
    );
    assert_eq!(search(&mut history, "ab"), HistorySearchResult::NotFound);
    assert!(rx.try_recv().is_err());
}

#[test]
fn ag_unavailable_history_can_be_retried() {
    let (tx, mut rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx);
    let mut history = ChatComposerHistory::new();
    history.set_metadata(test_thread_id(), /*log_id*/ 1, /*entry_count*/ 1);

    for entries in [None, Some(Vec::new())] {
        assert_eq!(history.navigate_up(&tx), None);
        assert!(history.is_navigating());
        assert!(rx.try_recv().is_ok());
        assert_eq!(
            history.on_thread_entries_response(test_thread_id(), /*log_id*/ 1, entries, &tx),
            HistoryEntryResponse::Ignored
        );
        assert!(!history.is_navigating());
    }
    assert_eq!(history.navigate_up(&tx), None);
    assert!(rx.try_recv().is_err());
}
