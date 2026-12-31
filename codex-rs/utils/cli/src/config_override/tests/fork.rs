use super::*;

// [ag] Check that the CLI accepts a prompt suggestion override.
#[test]
fn ag_prompt_suggestions_accepts_a_launch_override() {
    let overrides = CliConfigOverrides {
        raw_overrides: vec!["tui.suggestions.automatic=false".into()],
    };
    pretty_assertions::assert_eq!(
        overrides.legacy_keys().expect("prompt suggestion setting"),
        BTreeSet::from(["tui.suggestions.automatic".to_string()])
    );
}

#[test]
fn ag_blocking_questions_accept_a_launch_override() {
    let overrides = CliConfigOverrides {
        raw_overrides: vec![
            "tools.experimental_request_user_input.mode=wait".into(),
            "profiles.work.tools.experimental_request_user_input.mode=shortcut".into(),
        ],
    };
    pretty_assertions::assert_eq!(
        overrides.legacy_keys().expect("blocking question settings"),
        BTreeSet::from([
            "tools.experimental_request_user_input.mode".to_string(),
            "profiles.*.tools.experimental_request_user_input.mode".to_string(),
        ])
    );
}

#[test]
fn ag_obsolete_fork_overrides_identify_the_replacement() {
    for &(old, replacement) in codex_protocol::config_types::REMOVED_FORK_SETTINGS {
        let raw_overrides = vec![format!("{old}=true")];
        let err = CliConfigOverrides { raw_overrides }
            .legacy_keys()
            .unwrap_err();
        assert!(err.contains(replacement), "{err}");
    }
}
