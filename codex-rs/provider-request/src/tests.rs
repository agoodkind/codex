use super::*;
use codex_protocol::protocol::ReportedTokenDetails;

#[test]
fn ag_only_new_api_key_chats_seed_the_default() {
    let levels = ReasoningLevels {
        supported: &[],
        default: Some(&ReasoningEffort::Low),
    };
    assert_eq!(
        levels.for_new_api_key_chat(None),
        Some(ReasoningEffort::Low)
    );
    assert_eq!(levels.for_request(None, true), None);
    assert_eq!(levels.for_request(None, false), Some(ReasoningEffort::Low));
    assert_eq!(
        levels.for_request(Some(ReasoningEffort::Low), true),
        Some(ReasoningEffort::Low)
    );
    assert_eq!(levels.for_request(Some(ReasoningEffort::High), true), None);
    assert_eq!(
        levels.for_new_api_key_chat(Some(ReasoningEffort::High)),
        Some(ReasoningEffort::Low)
    );
}

#[test]
fn ag_explicit_none_disables_encrypted_reasoning_for_api_keys() {
    let levels = ReasoningLevels {
        supported: &[ReasoningEffortPreset {
            effort: ReasoningEffort::None,
            description: String::new(),
        }],
        default: Some(&ReasoningEffort::Low),
    };
    let choice = levels.for_new_api_key_chat(Some(ReasoningEffort::None));
    let request = levels.for_request(choice, true);
    assert_eq!(request, Some(ReasoningEffort::None));
    assert!(!include_encrypted_reasoning(true, true, request.as_ref()));
    assert!(!include_encrypted_reasoning(true, false, None));
    assert!(include_encrypted_reasoning(true, true, None));
    assert!(include_encrypted_reasoning(false, false, None));
}

#[test]
fn ag_external_api_key_requests_omit_client_metadata() {
    assert!(!include_client_metadata(true, false));
    assert!(include_client_metadata(true, true));
    assert!(include_client_metadata(false, false));
}

#[test]
fn ag_temporary_helpers_keep_context_without_counting_the_parent_model() {
    let usage = TokenUsage {
        input_tokens: 12,
        output_tokens: 5,
        total_tokens: 17,
        reported_details: Some(ReportedTokenDetails {
            cached: true,
            written: false,
            reasoning: false,
        }),
        ..Default::default()
    };
    let mut attributed = response_usage(&usage, "provider", "original");
    let rows = attributed.by_model.as_ref().unwrap();
    assert_eq!(rows[0].model, "original");
    assert_eq!(rows[0].provider, "provider");
    assert_eq!(rows[0].cached_input_tokens, Some(0));
    assert_eq!(rows[0].reasoning_output_tokens, None);

    attributed.reported_details = None;
    assert_eq!(response_usage(&attributed, "other", "new"), attributed);
    let info = TokenUsageInfo {
        total_token_usage: attributed.clone(),
        last_token_usage: attributed,
        last_usage_includes_reasoning: None,
        model_context_window: Some(100),
    };
    assert_eq!(fork_usage(info.clone(), false), info);
    let helper = fork_usage(info.clone(), true);
    assert_eq!(helper.total_token_usage.by_model, None);
    assert_eq!(helper.total_token_usage.total_tokens, 17);
    assert_eq!(helper.last_token_usage, info.last_token_usage);
}

#[test]
fn request_filters_tools_without_top_level_instructions() {
    let tools = std::sync::Arc::from(["function", "web_search"]);
    assert_eq!(
        &*visible_tools(std::sync::Arc::clone(&tools), false, |tool| *tool
            == "web_search"),
        &["web_search"],
    );
    let retained = visible_tools(std::sync::Arc::clone(&tools), true, |_| unreachable!());
    assert!(std::sync::Arc::ptr_eq(&tools, &retained));
}

#[test]
fn basic_guardian_keeps_the_schema_without_strict_validation() {
    let guardian = OutputSchema::for_request(Some(&"schema"), true);
    assert_eq!(guardian.schema, Some("schema"));
    assert!(!guardian.strict);
    let normal = OutputSchema::for_request(Some(&"schema"), false);
    assert_eq!(normal.schema, Some("schema"));
    assert!(normal.strict);
}

#[test]
fn provider_update_selects_the_client_and_catalog_together() {
    let updated = ProviderOwner::select(
        Some(ProviderOwner {
            client: "updated client",
            catalog: "updated catalog",
        }),
        || unreachable!(),
    );
    assert_eq!(
        (updated.client, updated.catalog),
        ("updated client", "updated catalog")
    );
    let default = ProviderOwner::select(None, || ProviderOwner {
        client: "default client",
        catalog: "default catalog",
    });
    assert_eq!(
        (default.client, default.catalog),
        ("default client", "default catalog")
    );
}
