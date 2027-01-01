use super::*;

#[test]
fn ag_recall_rejects_other_threads_and_replaced_logs() {
    let row = HistoryEntry {
        session_id: "other".into(),
        ts: 1,
        text: "current".into(),
    };
    assert_eq!(thread_entry_text("current", Some(row.clone())), None);
    assert_eq!(
        thread_entry_text("other", Some(row)).as_deref(),
        Some("current")
    );
    assert!(!current_thread(Some("current"), "other", Some(9), 9));
    assert!(!current_thread(Some("current"), "current", Some(9), 10));
    assert!(current_thread(Some("current"), "current", Some(9), 9));
}
