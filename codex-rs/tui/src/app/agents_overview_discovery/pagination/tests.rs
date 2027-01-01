use super::*;
use crate::app::agents_overview::tests::overview_thread;
use codex_app_server_protocol::ThreadStatus;

#[test]
fn ag_incomplete_pages_leave_the_last_valid_cursor_and_rows_intact() {
    let mut source = SourcePage::default();
    let id = ThreadId::new();
    let page = ThreadListResponse {
        data: vec![overview_thread(id, None, "A", ThreadStatus::Idle)],
        next_cursor: Some("older".into()),
        backwards_cursor: None,
        read_states: None,
    };
    assert!(source.accept(page.clone(), false));
    assert!(!source.accept(page, false));
    source.refresh(SourcePage::default(), &[]);
    assert_eq!(source.cursor.as_deref(), Some("older"));
    assert_eq!(source.rows.len(), 1);
    assert!(!source.exhausted);
    assert!(!source.retry_with_updated_order(-32602, "other field"));
    assert!(source.retry_with_updated_order(-32602, "unknown recency_at"));
    assert_eq!(source.sort_key, ThreadSortKey::UpdatedAt);
    assert_eq!(source.cursor, None);
}

#[test]
fn ag_pinned_history_rejects_a_cursor_cycle_after_intervening_pages() {
    let mut seen = HashSet::new();
    assert!(next_pin_page(&mut seen, Some("a".into())).is_ok());
    assert!(next_pin_page(&mut seen, Some("b".into())).is_ok());
    assert!(next_pin_page(&mut seen, Some("a".into())).is_err());
}
