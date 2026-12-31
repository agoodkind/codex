use super::*;
use serde_json::json;

#[test]
fn ag_legacy_and_keyed_providers_preserve_only_the_fields_present() {
    let mut legacy = toml::from_str::<TomlValue>(
        "[[model_providers]]\nid = 'work'\ndiscover_models = false\n[[model_providers.models]]\nid = 'code'"
    ).unwrap();
    let mut keyed = toml::from_str::<TomlValue>(
        "[model_providers.work]\ndiscover_models = false\n[[model_providers.work.models]]\nid = 'code'"
    ).unwrap();
    index_provider_entries(&mut legacy).unwrap();
    index_provider_entries(&mut keyed).unwrap();
    assert_eq!(legacy, keyed);
    let work = &keyed["model_providers"]["work"];
    assert!(work.get("name").is_none());
    assert_eq!(work["discover_models"].as_bool(), Some(false));
}

#[test]
fn ag_provider_names_default_only_for_custom_providers() {
    for source in [
        json!([{"id":"work"}, {"id":"openai"}]),
        json!({"work": {}, "openai": {}}),
    ] {
        let providers = deserialize_providers(source, |id| id == "openai").unwrap();
        assert_eq!(providers["work"].name, "work");
        assert!(providers["openai"].name.is_empty());
    }
}

#[test]
fn ag_legacy_ids_and_duplicate_model_ids_fail_validation() {
    for source in [
        "model_providers = [{id='work'}, {id='work'}]",
        "model_providers = [{id=' work'}]",
        "model_providers = [{name='missing'}]",
        "[model_providers.work]\nmodels = [{id='code'}, {id='code'}]",
        "[model_providers.work]\nmodel_settings = {}",
    ] {
        let mut config: TomlValue = toml::from_str(source).unwrap();
        assert!(index_provider_entries(&mut config).is_err());
    }
}

#[test]
fn ag_legacy_edits_match_the_id_before_appending_a_row() {
    use edit::Layout;
    use edit::Row;
    assert_eq!(edit::layout(None, false), Layout::Keyed);
    assert_eq!(edit::layout(Some(0), false), Layout::RemoveEmptyArray);
    assert_eq!(edit::layout(Some(1), false), Layout::LegacyList);
    assert_eq!(edit::layout(None, true), Layout::LegacyList);
    let ids = [Some("personal"), Some("work")];
    assert_eq!(
        edit::row("work", ids.into_iter(), true),
        Some(Row::Existing(1))
    );
    assert_eq!(edit::row("new", ids.into_iter(), true), Some(Row::Append));
    assert_eq!(edit::row("new", ids.into_iter(), false), None);
}

#[test]
fn ag_patch_distinguishes_omitted_cleared_and_replaced_fields() {
    let mut fields = patch::patch_fields([
        ("group", &None),
        ("account", &Some(None)),
        ("base_url", &Some(Some(" https://example.test ".into()))),
    ]);
    patch::model_fields(&mut fields, None, Some(false), Some(&[]), Some("")).unwrap();
    assert_eq!(
        fields,
        vec![
            ("account", None),
            ("base_url", Some(json!("https://example.test"))),
            ("discover_models", Some(json!(false))),
            ("models", None),
            ("name", None),
        ]
    );
}

#[test]
fn ag_explicit_ids_and_matching_model_overrides_survive_edits() {
    assert_eq!(
        patch::provider_name(None, None, Some("team.a"), None),
        Ok("team.a")
    );
    assert!(patch::validate_new_id("team.a", |_| false).is_ok());
    assert!(patch::validate_new_id("team.a", |id| id == "team.a").is_err());
    assert!(patch::validate_new_id(" team.a", |_| false).is_err());
    let existing: TomlValue =
        toml::from_str("models = [{id='code', reasoning={levels=['low']}}, {id='old'}]").unwrap();
    let mut fields = Vec::new();
    patch::model_fields(
        &mut fields,
        Some(&existing),
        None,
        Some(&["new".into(), "code".into()]),
        None,
    )
    .unwrap();
    assert_eq!(
        fields,
        vec![(
            "models",
            Some(json!([
                {"id":"new"}, {"id":"code","reasoning":{"levels":["low"]}}
            ]))
        )]
    );
}
