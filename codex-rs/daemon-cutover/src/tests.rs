use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_failed_promotion_keeps_the_successor_available_after_retries() {
    for phase in [Phase::Restarting, Phase::Promoted] {
        assert_eq!(
            phase.recovery(true, false, 0),
            Recovery::RetryForward(Duration::from_millis(250))
        );
        assert_eq!(phase.recovery(true, false, 2), Recovery::ResumePromotion);
        assert_eq!(phase.recovery(true, true, 0), Recovery::ResumePromotion);
    }
}

#[test]
fn ag_partial_handoff_retries_before_reversing_without_restart_loops() {
    assert_eq!(
        Phase::Routing.recovery(true, false, 0),
        Recovery::RetryForward(Duration::from_millis(250))
    );
    assert_eq!(
        Phase::Routing.recovery(true, false, 1),
        Recovery::RetryForward(Duration::from_millis(500))
    );
    assert_eq!(Phase::Routing.recovery(true, false, 2), Recovery::Rollback);
    assert_eq!(Phase::Routing.recovery(true, true, 0), Recovery::Rollback);
    assert_eq!(Phase::Routing.recovery(false, false, 0), Recovery::Rollback);
    for phase in [Phase::Starting, Phase::Reverting, Phase::Reverted] {
        assert_eq!(phase.recovery(true, false, 0), Recovery::Rollback);
    }
}

#[test]
fn ag_only_the_successor_can_read_recovery_data() {
    let phase = Phase::Restarting;
    assert!(phase.is_recovery_reader(true, 10, 20, 20));
    assert!(!phase.is_recovery_reader(false, 10, 20, 20));
    assert!(!phase.is_recovery_reader(true, 10, 20, 10));
    assert!(!phase.is_recovery_reader(true, 10, 10, 10));
    assert!(!phase.is_recovery_reader(true, 0, 20, 20));
    assert!(!phase.is_recovery_reader(true, 10, 0, 0));
    assert!(!Phase::Promoted.is_recovery_reader(true, 10, 20, 20));
}

#[test]
fn ag_retirement_distinguishes_a_returning_predecessor_from_another_process() {
    assert_eq!(PublicOwner::identify(10, None), PublicOwner::Unclaimed);
    assert_eq!(
        PublicOwner::identify(10, Some(10)),
        PublicOwner::Predecessor
    );
    assert_eq!(PublicOwner::identify(10, Some(11)), PublicOwner::Unexpected);
    assert!(Phase::Routing.can_recover_after_exit(true));
    assert!(!Phase::Routing.can_recover_after_exit(false));
    assert!(!Phase::Restarting.can_recover_after_exit(true));
}

#[test]
fn ag_only_a_promoted_public_successor_can_finish_package_selection() {
    assert_eq!(
        Phase::Promoted.interrupted_promotion(true, true),
        Promotion::SelectRelease
    );
    assert_eq!(
        Phase::Promoted.interrupted_promotion(true, false),
        Promotion::CheckMarker
    );
    assert_eq!(
        Phase::Promoted.interrupted_promotion(false, false),
        Promotion::RejectSelection
    );
    assert_eq!(
        Phase::Restarting.interrupted_promotion(true, false),
        Promotion::RejectSelection
    );
    assert_eq!(
        Phase::Restarting.interrupted_promotion(false, true),
        Promotion::Resume
    );
}
