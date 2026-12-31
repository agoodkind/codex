use super::*;

#[test]
fn ag_pause_requires_the_requested_active_regular_turn() {
    let ready = pause_status("turn", "turn", false, true, false);
    assert_eq!(ready, PauseStatus::Ready);
    assert_eq!(
        pause_status("old", "new", false, false, false),
        PauseStatus::NotActive
    );
    assert_eq!(
        pause_status("turn", "turn", true, true, true),
        PauseStatus::NotActive
    );
    assert_eq!(
        pause_status("turn", "turn", false, false, false),
        PauseStatus::Unsupported
    );
    assert_eq!(
        pause_status("turn", "turn", false, true, true),
        PauseStatus::Unsupported
    );
}

#[test]
fn ag_only_command_review_allows_one_startup_and_one_approval() {
    let command = PausedPrompt::<u8>::Command;
    assert!(command.publications_match(1, || 1));
    assert!(!command.publications_match(1, || 0));
    assert!(!command.publications_match(2, || 1));
    assert!(command.elicitations_match(|| panic!("unexpected pause read"), || true));
    for prompt in [PausedPrompt::Input(1), PausedPrompt::Permissions(2)] {
        assert!(prompt.publications_match(0, || 0));
        assert!(!prompt.publications_match(0, || 1));
        assert!(prompt.elicitations_match(|| false, || true));
        assert!(!prompt.elicitations_match(|| false, || false));
    }
    let idle = PausedPrompt::<u8>::None;
    assert!(idle.publications_match(0, || 0));
    assert!(!idle.elicitations_match(|| true, || panic!("unexpected question read")));
}

#[test]
fn ag_tree_counts_only_waiting_children_and_recoverable_reports() {
    let watchers = [("waiting", 2), ("finished", 1)];
    assert_eq!(
        expected_members(
            3,
            &["waiting"],
            watchers.iter().map(|(id, count)| (id, count))
        ),
        5
    );
    let pending = [(1, 3), (2, 1)];
    assert_eq!(expected_receipts(2, pending, true, |_| true), Ok(6));
    assert_eq!(
        expected_receipts(2, pending, true, |id| id == 1),
        Err(IdleUpdateBlocker::PendingMail)
    );
    assert_eq!(
        expected_receipts(2, pending, false, |_| panic!("must not reopen")),
        Err(IdleUpdateBlocker::PendingMail)
    );
}
