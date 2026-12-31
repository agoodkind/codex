use super::*;
use codex_model_provider_info::ConfiguredModel;
use codex_model_provider_info::ModelReasoningSettings;
use codex_protocol::openai_models::ReasoningEffort;
use serde_json::json;

fn resolve(id: &str) -> ModelInfo {
    let body = json!({"models": [{
        "slug": id,
        "display_name": "Catalog label",
        "default_reasoning_level": "low",
        "supported_reasoning_levels": [{"effort":"low", "description":"Fast"}],
        "shell_type": "shell_command",
        "visibility": "list",
        "supported_in_api": true,
        "priority": 7,
        "context_window": 8192,
        "truncation_policy": {"mode":"tokens", "limit":10000}
    }]});
    decode_provider_models(
        &serde_json::to_vec(&body).unwrap(),
        false,
        |_| unreachable!(),
    )
    .unwrap()
    .remove(0)
}

#[test]
fn ag_public_list_requires_opt_in_and_excludes_non_text_models() {
    let body = br#"{"data":[{"id":"a/whisper-1"},{"id":"code"},{"id":"text-embedding-3"}]}"#;
    assert!(decode_provider_models(body, false, resolve).is_err());
    let models = decode_provider_models(body, true, resolve).unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].slug, "code");
    assert_eq!(models[0].display_name, "code");
    assert_eq!(models[0].priority, 0);
    assert!(!models[0].supports_reasoning_effort_updates);
    assert!(!models[0].use_responses_lite);
}

#[test]
fn ag_named_keys_ignore_the_shared_catalog_unless_discovery_is_disabled() {
    let mut provider = ModelProviderInfo {
        env_key: Some("EXAMPLE_MODEL_KEY".into()),
        models: Some(vec![ConfiguredModel {
            id: "custom".into(),
            reasoning: None,
        }]),
        ..Default::default()
    };
    let shared = || {
        Some(ModelsResponse {
            models: vec![resolve("shared")],
        })
    };
    assert!(matches!(
        select(&provider, shared(), resolve),
        Source::Discover {
            provider_catalog: true
        }
    ));
    provider.discover_models = Some(false);
    let Source::Static(catalog) = select(&provider, shared(), resolve) else {
        panic!("expected configured models");
    };
    assert_eq!(catalog.models.len(), 1);
    assert_eq!(catalog.models[0].slug, "custom");
}

#[test]
fn ag_static_overrides_preserve_matching_capabilities_and_append_missing_ids() {
    let provider = ModelProviderInfo {
        models: Some(vec![
            ConfiguredModel {
                id: "code".into(),
                reasoning: Some(ModelReasoningSettings {
                    reasoning_efforts: vec![ReasoningEffort::Low, ReasoningEffort::High],
                    default_reasoning_effort: Some(ReasoningEffort::High),
                    supports_reasoning_summary: Some(true),
                }),
            },
            ConfiguredModel {
                id: "new".into(),
                reasoning: None,
            },
        ]),
        ..Default::default()
    };
    let shared = ModelsResponse {
        models: vec![resolve("code")],
    };
    let Source::Static(catalog) = select(&provider, Some(shared), resolve) else {
        panic!("expected a static catalog");
    };
    let [existing, added] = &catalog.models[..] else {
        panic!("expected two models");
    };
    assert_eq!(existing.display_name, "Catalog label");
    assert_eq!(existing.supported_reasoning_levels[0].description, "Fast");
    assert_eq!(
        existing.default_reasoning_level,
        Some(ReasoningEffort::High)
    );
    assert!(existing.supports_reasoning_summary_parameter);
    assert_eq!(added.slug, "new");
    assert_eq!(added.priority, 8);
}
