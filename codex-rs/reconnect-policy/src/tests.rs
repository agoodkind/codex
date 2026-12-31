use super::*;

#[test]
fn ag_writer_retry_requires_a_matching_handoff_and_time_for_another_attempt() {
    let chat = ("local", "chat");
    let other = ("other", "chat");
    let mut remote = Handoff::new(None, Some(chat));
    remote.refused_by_update();
    assert!(!remote.retry_writer(Duration::from_secs(120)));
    assert_eq!(remote.timed_out(), None);

    let mut recovery = Handoff::new(Some(chat), Some(other));
    assert!(!recovery.retry_writer(Duration::from_secs(120)));
    assert_eq!(Handoff::new(Some(chat), Some(other)).timed_out(), None);

    recovery.refused_by_update();
    assert!(recovery.retry_writer(Duration::from_secs(9)));
    assert!(!recovery.retry_writer(Duration::from_secs(8)));
    assert_eq!(recovery.timed_out(), Some(chat));
    assert_eq!(Handoff::new(Some(chat), Some(chat)).timed_out(), Some(chat));
}

#[test]
fn ag_owner_change_ends_the_wait_only_for_a_ready_owner() {
    let thread = |id, updating, retiring| OwnerChange::Thread {
        id,
        updating,
        retiring,
    };
    assert!(!thread("other", false, false).ready_for("chat"));
    assert!(!thread("chat", false, true).ready_for("chat"));
    assert!(!thread("chat", true, false).ready_for("chat"));
    assert!(thread("chat", false, false).ready_for("chat"));
    assert!(!OwnerChange::Daemon { updating: true }.ready_for("chat"));
    assert!(OwnerChange::Daemon { updating: false }.ready_for("chat"));
}
