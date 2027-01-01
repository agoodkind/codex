use super::*;

#[test]
fn ag_provider_patch_preserves_omitted_fields_and_clears_explicit_empty_values() {
    assert_eq!(optional_field(None), None);
    assert_eq!(optional_field(Some(&String::new())), Some(None));
    assert_eq!(model_ids(None), None);
    assert_eq!(model_ids(Some(" , ")), Some(Vec::new()));
    assert_eq!(
        model_ids(Some(" main, ,worker ")),
        Some(vec!["main".into(), "worker".into()])
    );
    assert_eq!(discovery(None), Ok(None));
    assert_eq!(discovery(Some("Off")), Ok(Some(false)));
    assert_eq!(discovery(Some("On")), Ok(Some(true)));
    assert!(discovery(Some("other")).is_err());
    assert!(validate_variable("TEAM_KEY", "").is_err());
    assert!(validate_variable("1KEY", "https://example.com").is_err());
}

#[test]
fn ag_catalog_invalidation_skips_display_renames_and_other_providers() {
    let mut edit = GatewayEdit {
        endpoint_changed: false,
        key_changed: false,
        display_rename: true,
    };
    assert_eq!(affected_catalog("a", Some(edit)), None);
    edit = GatewayEdit {
        endpoint_changed: true,
        key_changed: false,
        display_rename: true,
    };
    assert_eq!(affected_catalog("a", Some(edit)), Some("a"));
    assert_eq!(affected_catalog("a", None), Some("a"));
    assert!(includes_catalog("a", None));
    assert!(includes_catalog("a", Some("a")));
    assert!(!includes_catalog("a", Some("b")));
    assert!(select_catalog(false, Some("a"), "a", || false));
    assert!(!select_catalog(false, Some("a"), "a", || true));
    assert!(!select_catalog(true, Some("a"), "b", || false));
}

#[test]
fn ag_active_selection_distinguishes_an_omitted_speed_from_a_reset() {
    let mut switch = ActiveSwitch {
        provider: None,
        model: Some("current"),
        effort: None,
        tier: None,
        permissions: false,
        approval_policy: false,
        approvals_reviewer: false,
    };
    assert_eq!(
        switch.changes_reply("current", None, Some("fast")),
        Ok(false)
    );
    switch.tier = Some(None);
    assert_eq!(
        switch.changes_reply("current", None, Some("fast")),
        Ok(true)
    );
    switch.provider = Some("other");
    assert_eq!(switch.changes_reply("current", None, None), Ok(true));
    switch.approval_policy = true;
    assert!(switch.changes_reply("current", None, None).is_err());
    assert!(validate_model(&[], "missing").is_err());
}
