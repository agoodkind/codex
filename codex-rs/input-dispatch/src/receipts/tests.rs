use super::*;

#[test]
fn ag_recovery_retries_a_verified_message_once_and_keeps_ambiguous_input_for_review() {
    let mut tracked = HashSet::from([
        "sent".into(),
        "legacy".into(),
        "answer".into(),
        "pending".into(),
    ]);
    let missing = HashSet::from(["sent".into(), "legacy".into(), "answer".into()]);
    let continuations = HashMap::from([("sent".into(), "successor".into())]);
    let mut recovery = Recovery {
        tracked: &mut tracked,
        missing: &missing,
        continuations: &continuations,
        retry_later: true,
    };
    assert_eq!(
        recovery.reconcile(Source::Prompt, "pending", false),
        Resolution::Keep
    );
    assert_eq!(
        recovery.reconcile(Source::Prompt, "sent", false),
        Resolution::RetryLiteral {
            client_id: "sent".into(),
            continuation: Some("successor".into())
        }
    );
    assert_eq!(
        recovery.reconcile(Source::Prompt, "sent", false),
        Resolution::Keep
    );
    recovery.retry_later = false;
    assert_eq!(
        recovery.reconcile(Source::QuestionAnswer, "answer", false),
        Resolution::Keep
    );
    assert_eq!(
        recovery.reconcile(Source::Prompt, "legacy", true),
        Resolution::Review("legacy".into())
    );
    assert_eq!(
        recovery.reconcile(Source::Prompt, "pending", false),
        Resolution::Review("pending".into())
    );
}

#[test]
fn ag_only_the_verified_active_continuation_accepts_a_retry() {
    let retry = Continuation {
        target: Some("successor"),
        preparing_images: false,
        pending_start: false,
        rejected_steers: false,
        reviewing: false,
    };
    assert!(retry.can_steer(|| false, Some("successor")));
    assert!(!retry.can_steer(|| false, Some("other")));
    assert!(!retry.can_steer(|| true, Some("successor")));
}
