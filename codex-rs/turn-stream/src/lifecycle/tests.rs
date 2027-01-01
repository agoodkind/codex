use super::*;

#[test]
fn ag_pending_mode_applies_once_and_survives_a_stale_reply() {
    let mut pending = Some("plan");
    assert_eq!(mode_at_start(pending, true, false), pending);
    assert_eq!(mode_at_start(pending, true, true), None);
    assert_eq!(mode_at_start(pending, false, false), None);
    settle_mode(&mut pending, &"default");
    assert_eq!(pending, Some("plan"));
    settle_mode(&mut pending, &"plan");
    assert_eq!(pending, None);
}

#[test]
fn ag_resume_ignores_unrelated_reasoning_until_the_next_item() {
    let resumed = ResumedReasoning {
        turn: "turn",
        item: Some("summary"),
    };
    assert!(!resumed.accepts_update("older", || false));
    assert!(!resumed.accepts_update("turn", || true));
    assert!(resumed.accepts_update("turn", || false));
    assert!(!resumed.finish_before("turn", "summary", false));
    assert!(!resumed.finish_before("turn", "next", true));
    assert!(resumed.finish_before("turn", "next", false));
}
