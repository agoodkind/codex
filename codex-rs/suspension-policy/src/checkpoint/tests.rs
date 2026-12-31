use super::*;

#[test]
fn ag_temporary_history_needs_a_local_root_or_a_child_with_a_parent() {
    assert!(can_capture(true, false, false, false, false));
    assert!(can_capture(true, false, false, true, true));
    assert!(!can_capture(true, false, false, true, false));
    assert!(!can_capture(true, false, true, false, false));
    assert!(!can_capture(true, true, false, false, false));
    assert!(!can_capture(false, false, false, false, false));
}

#[test]
fn ag_checkpoint_rejects_new_history_input_or_turn() {
    let checkpoint = Checkpoint {
        revision: 8,
        sequence: 3,
        turn: Some("turn".into()),
    };
    assert!(checkpoint.matches(8, 3, Some("turn")));
    assert!(!checkpoint.matches(9, 3, Some("turn")));
    assert!(!checkpoint.matches(8, 4, Some("turn")));
    assert!(!checkpoint.matches(8, 3, Some("next")));
    assert!(!checkpoint.matches(8, 3, None));
}

#[test]
fn ag_idle_child_preserves_previous_status_and_checks_unread_reports() {
    let previous = || Some(String::from("last"));
    assert_eq!(
        child_history(false, true, previous()),
        ChildHistory::RecordStatus("last".into())
    );
    assert_eq!(
        child_history(true, true, previous()),
        ChildHistory::Unchanged
    );
    assert_eq!(
        child_history(false, false, previous()),
        ChildHistory::Unchanged
    );
    assert_eq!(child_history(false, true, None), ChildHistory::Unchanged);
    assert!(needs_wake_check(false, 1));
    assert!(!needs_wake_check(true, 1));
    assert!(!needs_wake_check(false, 0));
}
