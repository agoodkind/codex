use super::*;

#[test]
fn ag_pending_review_respects_manual_renames() {
    let mut progress = Progress::default();
    assert!(progress.record("first".into(), true, true));
    assert_eq!(progress.take_review(true), None);
    progress.saved(None);
    assert_eq!(progress.take_review(false), None);
    assert!(!progress.record("second".into(), false, false));
}

#[test]
fn ag_saved_turns_count_toward_the_next_review() -> serde_json::Result<()> {
    let saved = r#"{"generated_title":"fix-login-timeout","completed":4,"last_turn":"four"}"#;
    let mut progress: Progress = serde_json::from_str(saved)?;
    assert!(!progress.record("four".into(), false, false));
    assert!(progress.record("five".into(), false, false));
    let mut record = serde_json::to_value(&progress)?;
    let mut reopened: Progress = serde_json::from_value(record.clone())?;
    assert!(!reopened.record("five".into(), false, false));
    assert_eq!(reopened.take_review(false), None);
    record["version"] = serde_json::json!("v2");
    assert!(serde_json::from_value::<Progress>(record).is_err());
    assert_eq!(
        progress.take_review(false),
        Some(("five".into(), "fix-login-timeout".into()))
    );
    assert_eq!(progress.take_review(false), None);
    Ok(())
}

#[test]
fn ag_title_limits_count_characters_and_keep_whole_words() {
    let title = "é-a-b";
    assert_eq!(validate(title.into(), 5).as_deref(), Some(title));
    assert!(validate(title.into(), 4).is_none());
    for invalid in [
        "only-two",
        "too--many",
        "do-Not-save",
        "one-two-three-four-five-six",
    ] {
        assert!(validate(invalid.into(), 36).is_none());
    }
}

#[test]
fn ag_rename_rejects_stale_chats_and_requires_model_access() {
    use crate::RenameReadiness;

    assert!(matches!(
        crate::rename_readiness(false, true, false),
        RenameReadiness::Stale
    ));
    assert!(matches!(
        crate::rename_readiness(true, false, true),
        RenameReadiness::WaitingForWorkspace
    ));
    assert!(matches!(
        crate::rename_readiness(true, false, false),
        RenameReadiness::ProviderUnavailable
    ));
    assert!(matches!(
        crate::rename_readiness(true, true, false),
        RenameReadiness::Ready
    ));
}
