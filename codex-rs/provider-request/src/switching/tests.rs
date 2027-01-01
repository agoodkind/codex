use super::*;

#[test]
fn ag_switch_requires_provider_settings_and_respects_saved_intent() {
    assert!(check_provider(true, false).is_err());
    assert!(check_provider(true, true).is_ok());
    assert_eq!(changes_model(false, "a", "a", || unreachable!()), Ok(false));
    assert!(changes_model(true, "a", "a", || true).is_err());
    assert_eq!(changes_model(false, "a", "b", || false), Ok(true));
}

#[test]
fn ag_live_choice_and_cleared_chat_default_are_independent() {
    let high = Some(ReasoningEffort::High);
    assert_eq!(
        restore_efforts(high.clone(), Some(None), None),
        (None, None)
    );
    assert_eq!(
        restore_efforts(high.clone(), None, Some(None)),
        (high, None)
    );
}

#[test]
fn ag_only_effective_changes_restart_sampling() {
    let current = Sampling {
        effort: None,
        tier: None,
    };
    assert_eq!(current.requires_restart(&current, false, false), Ok(false));
    assert_eq!(current.requires_restart(&current, true, false), Ok(true));
    assert!(current.requires_restart(&current, false, true).is_err());
    let faster = Sampling {
        tier: Some("fast"),
        effort: None,
    };
    assert_eq!(faster.requires_restart(&current, false, true), Ok(true));
    let low = Sampling {
        tier: None,
        effort: Some(ReasoningEffort::Low),
    };
    assert_eq!(low.requires_restart(&current, false, false), Ok(true));
}

#[test]
fn ag_stale_or_finishing_replacement_is_rejected() {
    assert!(validate_replacement_settings(true, || false).is_ok());
    assert!(validate_replacement_settings(false, || unreachable!()).is_err());
    assert!(validate_replacement_settings(true, || true).is_err());
    assert!(validate_replacement_generation(true, false));
    assert!(!validate_replacement_generation(true, true));
    assert!(!validate_replacement_generation(false, false));
}
