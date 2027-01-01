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
    let restore = |chat, live| {
        ModeTransition::LeavePlan.efforts(None, None, || SavedEfforts {
            configured: high.clone(),
            chat,
            live,
        })
    };
    assert_eq!(
        restore(Some(None), None),
        EffortOverrides::shared(Some(None))
    );
    assert_eq!(
        restore(None, Some(None)),
        EffortOverrides {
            chat: Some(high),
            live: Some(None),
        }
    );
}

#[test]
fn ag_mode_switch_preserves_independent_provider_efforts() {
    let plan = ModeTransition::between(ModeKind::Default, ModeKind::Plan);
    assert_eq!(plan, Some(ModeTransition::EnterPlan));
    assert_eq!(
        ModeTransition::between(ModeKind::Plan, ModeKind::Plan),
        None
    );
    assert_eq!(
        ModeTransition::between(ModeKind::Plan, ModeKind::Default),
        Some(ModeTransition::LeavePlan)
    );
    let preset = Some(Some(ReasoningEffort::Low));
    let enter = plan.unwrap();
    assert_eq!(
        enter.efforts(preset.clone(), None, || unreachable!()),
        EffortOverrides::shared(preset.clone())
    );
    let override_effort = ReasoningEffort::Medium;
    let efforts = enter.efforts(preset, Some(override_effort.clone()), || unreachable!());
    assert_eq!(
        efforts.with_provider_defaults(Some(ReasoningEffort::High), None),
        EffortOverrides {
            chat: Some(Some(ReasoningEffort::High)),
            live: Some(Some(override_effort)),
        }
    );
}

#[test]
fn ag_only_effective_changes_restart_sampling() {
    let current = Sampling {
        effort: None,
        tier: None,
    };
    assert_eq!(
        current.requires_restart(&current, RequestChanges::default()),
        Ok(false)
    );
    for change in [
        RequestChanges {
            model: true,
            ..Default::default()
        },
        RequestChanges {
            mode: true,
            ..Default::default()
        },
        RequestChanges {
            subagent: true,
            ..Default::default()
        },
    ] {
        assert_eq!(current.requires_restart(&current, change), Ok(true));
    }
    let requested_tier = || RequestChanges {
        requested_tier: true,
        ..Default::default()
    };
    assert!(
        current
            .requires_restart(&current, requested_tier())
            .is_err()
    );
    let faster = Sampling {
        tier: Some("fast"),
        effort: None,
    };
    assert_eq!(
        faster.requires_restart(&current, requested_tier()),
        Ok(true)
    );
    let low = Sampling {
        tier: None,
        effort: Some(ReasoningEffort::Low),
    };
    assert_eq!(
        low.requires_restart(&current, RequestChanges::default()),
        Ok(true)
    );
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
