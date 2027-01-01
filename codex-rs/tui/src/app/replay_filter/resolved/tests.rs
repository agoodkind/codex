use super::CodexErrorInfo;
use super::obsolete;

#[test]
fn ag_replay_keeps_the_latest_precaution_and_unrelated_failures() {
    let precaution = CodexErrorInfo::MisalignmentPolicyViolation;
    assert!(obsolete("current", "previous", Some(&precaution)));
    assert!(!obsolete("current", "current", Some(&precaution)));
    assert!(!obsolete(
        "current",
        "previous",
        Some(&CodexErrorInfo::Other)
    ));
}
