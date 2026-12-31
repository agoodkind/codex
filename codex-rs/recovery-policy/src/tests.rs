use super::*;

#[test]
fn ag_registered_recovery_shares_ownership_unless_forced() {
    assert!(!ResumeSource::Daemon.exclusive(false, || true));
    assert!(ResumeSource::Daemon.exclusive(false, || false));
    assert!(ResumeSource::Client.exclusive(true, || unreachable!()));
    assert!(!ResumeSource::Client.exclusive(false, || unreachable!()));
    assert!(ResumeSource::Handoff.exclusive(false, || unreachable!()));
}

#[test]
fn ag_handoff_preserves_a_cleared_effort_and_overrides_history() {
    let mut configured = Some("high");
    restore_effort(&mut configured, None, false);
    assert_eq!(configured, Some("high"));
    restore_effort(&mut configured, Some(&None), false);
    assert_eq!(configured, None);
    restore_effort(&mut configured, Some(&Some("low")), true);
    assert_eq!(configured, Some("low"));
    restore_effort(&mut configured, None, true);
    assert_eq!(configured, None);
}

#[test]
fn ag_only_root_chats_with_the_right_storage_can_checkpoint() {
    assert_eq!(
        Checkpoint::select(false, false, false, false),
        Some(Checkpoint::SaveHistory)
    );
    assert_eq!(
        Checkpoint::select(false, false, true, true),
        Some(Checkpoint::ReserveTemporary)
    );
    for ephemeral in [false, true] {
        assert_eq!(
            Checkpoint::select(false, false, ephemeral, !ephemeral),
            None
        );
        assert_eq!(Checkpoint::select(true, false, ephemeral, ephemeral), None);
        assert_eq!(Checkpoint::select(false, true, ephemeral, ephemeral), None);
    }
}

#[test]
fn ag_temporary_resume_requires_an_active_matching_ticket_without_a_path() {
    assert!(can_reattach(false, Some(1), Some(1)));
    assert!(!can_reattach(false, Some(1), Some(2)));
    assert!(!can_reattach(true, Some(1), Some(1)));
    assert!(!can_reattach::<u8>(false, None, None));
    assert!(!can_reattach(false, None, Some(1)));
}
