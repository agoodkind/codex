use super::Preference;
use super::Selection;
use super::resumed_model;
use super::select;

fn default_choice() -> Option<Preference<'static>> {
    Some(Preference::Default {
        provider: "other",
        model: "configured",
    })
}

#[test]
fn ag_force_replaces_both_requested_fields_before_validation() {
    let choice = Preference::Force {
        provider: "other",
        model: "configured",
    };
    assert_eq!(
        select(Some(choice), Some("explicit"), None),
        Ok(Selection {
            provider: Some("other"),
            model: Some("configured"),
        })
    );
}

#[test]
fn ag_default_only_applies_when_both_fields_are_absent() {
    assert_eq!(
        select(default_choice(), None, None),
        Ok(Selection {
            provider: Some("other"),
            model: Some("configured"),
        })
    );
    assert_eq!(
        select(default_choice(), None, Some("explicit")),
        Ok(Selection {
            provider: None,
            model: Some("explicit"),
        })
    );
}

#[test]
fn ag_prefer_keeps_the_requested_account_or_inherits() {
    for (provider, model) in [(None, None), (Some("local"), Some("explicit"))] {
        assert_eq!(
            select(Some(Preference::Prefer), provider, model),
            Ok(Selection { provider, model })
        );
    }
}

#[test]
fn ag_explicit_providers_require_a_nonempty_provider_and_model() {
    for (provider, model) in [
        ("other", None),
        ("other", Some(" ")),
        (" ", Some("explicit")),
    ] {
        assert_eq!(
            select(default_choice(), Some(provider), model),
            Err("Specify both model_provider and model for the subagent.".to_owned())
        );
    }
}

#[test]
fn ag_resume_only_restores_effort_with_the_saved_model() {
    assert_eq!(resumed_model(None, Some("high")), None);
    assert_eq!(
        resumed_model::<&str>(Some("stored".into()), None),
        Some(("stored".into(), None))
    );
    assert_eq!(
        resumed_model(Some("stored".into()), Some("high")),
        Some(("stored".into(), Some("high")))
    );
}
