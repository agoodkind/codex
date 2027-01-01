use super::*;
use crate::app::agents_overview::tests::overview_thread;

#[test]
fn ag_only_current_search_matches_survive_an_archive_and_rejoin_active_rows() {
    let id = ThreadId::new();
    let mut rows = OverviewThreads::default();
    let row = overview_thread(id, None, "Saved task", ThreadStatus::Idle);
    rows.threads.insert(id, Some(row));
    assert!(
        rows.archive_match(id, false, true, || true, "task")
            .is_none()
    );
    assert!(
        rows.archive_match(id, true, true, || false, "task")
            .is_none()
    );
    let saved = rows.archive_match(id, true, true, || true, "TASK");
    rows.threads.remove(&id);
    rows.record_archive(id, saved, true);
    assert_eq!(rows.search_matches[&id].status, ThreadStatus::NotLoaded);
    assert!(rows.unread.contains(&id));
    rows.restore_archive(id, None);
    assert!(rows.threads.contains_key(&id));
    assert!(!rows.search_matches.contains_key(&id));
    assert!(!rows.archived_threads.contains(&id));
    assert!(rows.refresh_thread_ids.contains(&id));
}
