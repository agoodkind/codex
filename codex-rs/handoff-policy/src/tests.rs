use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_handoff_adds_pending_approvals_after_unowned_journal_chats() {
    let owned = ThreadId::from_u128(1).to_string();
    let journal = ThreadId::from_u128(3).to_string();
    let approval = ThreadId::from_u128(2).to_string();
    let plan = select(
        &HashSet::from([owned.clone()]),
        vec![owned.clone(), "invalid".into(), journal.clone()],
        vec![owned, journal.clone(), approval.clone(), approval.clone()],
    );
    assert_eq!(plan.inspect, [journal.clone(), approval.clone()]);
    assert_eq!(plan.pending, BTreeSet::from([approval, journal]));
}

#[test]
fn ag_handoff_requires_a_canonical_untransferred_history_id() -> Result<(), uuid::Error> {
    let thread = ThreadId::from_u128(0xabcdef);
    let id = thread.to_string();
    let mut transferred = HashSet::new();
    assert_eq!(history_thread(&id, &transferred)?, Some(thread));
    assert_eq!(history_thread(&id.to_uppercase(), &transferred)?, None);
    transferred.insert(id.clone());
    assert_eq!(history_thread(&id, &transferred)?, None);
    assert!(history_thread("invalid", &transferred).is_err());
    Ok(())
}
