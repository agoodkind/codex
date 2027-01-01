use super::*;
use crate::app::agents_overview::tests::overview_thread;

#[test]
fn ag_current_editor_takes_precedence_over_saved_blank_drafts() {
    let id = ThreadId::new();
    let blank = overview_thread(id, None, "", Status::Idle);
    let mut rows = OverviewThreads::default();
    rows.update_draft(id, true);
    let visible = |rows: &OverviewThreads, draft| {
        rows.row_state(id, &blank, draft, false, || false, || false)
    };
    assert!(visible(&rows, Draft::Saved(false)).is_some());
    assert!(visible(&rows, Draft::Current(false)).is_none());
    rows.archived_threads.insert(id);
    assert!(!visible(&rows, Draft::Current(true)).unwrap().archived);
    rows.search_matches.insert(id, blank.clone());
    assert!(visible(&rows, Draft::Current(true)).unwrap().archived);
    rows.hidden_threads.insert(id);
    assert!(visible(&rows, Draft::Current(true)).is_none());
}
