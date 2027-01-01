use super::*;
use codex_protocol::openai_models::ReasoningEffortPreset;

fn model(provider: &str) -> ModelChoice {
    ModelChoice {
        provider_name: provider.to_uppercase(),
        provider: provider.into(),
        model: ModelPreset {
            id: "shared-model".into(),
            model: "shared-model".into(),
            display_name: "Shared Model".into(),
            description: "Handles coding tasks.".into(),
            model_specialty: None,
            default_reasoning_effort: ReasoningEffort::Low,
            supports_reasoning_summary: false,
            supported_reasoning_efforts: vec![ReasoningEffortPreset {
                effort: ReasoningEffort::High,
                description: "Allow more time for reasoning.".into(),
            }],
            supports_personality: false,
            additional_speed_tiers: Vec::new(),
            service_tiers: Vec::new(),
            default_service_tier: None,
            available_access_programs: None,
            is_default: false,
            upgrade: None,
            show_in_picker: true,
            multi_agent_version: None,
            availability_nux: None,
            supported_in_api: true,
            input_modalities: Vec::new(),
        },
    }
}

fn proposal() -> Value {
    json!({
        "name": "Implementation Team",
        "level": "review",
        "explanation": "Two independent tasks can run together while the coordinator reviews changes.",
        "coordinator": {"model_index": 0, "reasoning_effort": "high", "reason": "Use more reasoning to review both changes."},
        "subagents": [
            {"capability": "balanced", "target": {"model_index": 1, "reasoning_effort": null, "reason": "Implement the first change."}},
            {"capability": "balanced", "target": {"model_index": 1, "reasoning_effort": null, "reason": "Implement the second change."}},
        ],
    })
}

#[test]
fn ag_recommendation_uses_catalog_providers_and_assigns_distinct_draft_ids() -> Result<()> {
    let models = [model("primary"), model("secondary")];
    let config = Delegation::default();
    let response = format!("```json\n{}\n```", proposal());
    let recommendation = parse(&response, &models, &config)?;
    assert_eq!(recommendation.level, CoordinationLevel::Review);
    assert_eq!(recommendation.team.coordinator.provider, "primary");
    assert_eq!(
        recommendation.team.coordinator.reasoning_effort,
        Some(ReasoningEffort::High)
    );
    let [first, second] = recommendation.team.subagents.as_slice() else {
        panic!("Expected two subagents.");
    };
    assert_eq!(first.target.provider, "secondary");
    assert_eq!(first.target.reasoning_effort, None);
    assert_eq!(first.capability, second.capability);
    assert_ne!(first.id, second.id);
    assert!(
        recommendation
            .explanation
            .contains("Implement the first change.")
    );
    assert_ne!(
        recommendation.team.id,
        parse(&response, &models, &config)?.team.id
    );
    Ok(())
}

#[test]
fn ag_recommendation_rejects_unavailable_models_unsupported_effort_and_empty_teams() {
    let models = [model("primary"), model("secondary")];
    let config = Delegation::default();
    let mut outside_catalog = proposal();
    outside_catalog["coordinator"]["model_index"] = json!(2);
    assert!(parse(&outside_catalog.to_string(), &models, &config).is_err());

    let mut unsupported = proposal();
    unsupported["coordinator"]["reasoning_effort"] = json!("unsupported");
    assert!(parse(&unsupported.to_string(), &models, &config).is_err());

    let mut empty = proposal();
    empty["subagents"] = json!([]);
    assert!(parse(&empty.to_string(), &models, &config).is_err());
}

#[test]
fn ag_prefill_preserves_unanswered_setup_questions() -> Result<()> {
    let response =
        r#"{"work":" implement changes ","priority":null,"coordination":"review","providers":" "}"#;
    let answers = parse_answers(response)?;
    assert_eq!(answers.work.as_deref(), Some("implement changes"));
    assert_eq!(answers.coordination.as_deref(), Some("review"));
    assert!(answers.priority.is_none());
    assert!(answers.providers.is_none());
    Ok(())
}

#[test]
fn ag_revision_prompt_includes_current_choices_without_saved_ids() -> Result<()> {
    let mut models = [model("primary"), model("secondary"), model("hidden")];
    models[2].model.show_in_picker = false;
    let previous = parse(&proposal().to_string(), &models, &Delegation::default())?;
    let config = Delegation {
        teams: vec![previous.team.clone()],
        ..Delegation::default()
    };
    let prompt = prompt(
        &Answers::default(),
        "Build an implementation team.",
        &["Use lower reasoning effort for the coordinator.".into()],
        &config,
        &models,
        Some(&previous),
    );
    let (_, input) = prompt
        .rsplit_once("\n\n")
        .ok_or_else(|| eyre!("The prompt must include setup input."))?;
    let input: Value = serde_json::from_str(input)?;
    assert_eq!(input["previous_draft"]["coordinator"]["model_index"], 0);
    assert_eq!(
        input["previous_draft"]["coordinator"]["reasoning_effort"],
        "high"
    );
    assert_eq!(input["available_models"].as_array().map(Vec::len), Some(2));
    assert_eq!(input["saved_team_names"][0], "Implementation Team");
    assert!(!prompt.contains(&previous.team.id));
    assert!(!prompt.contains("\"primary\""));
    assert!(parse(&proposal().to_string(), &models, &config).is_err());
    Ok(())
}
