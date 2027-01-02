use super::*;
use pretty_assertions::assert_eq;

fn legacy() -> Delegation {
    toml::from_str(
        r#"
        [[pairs]]
        coordinator = { provider = "openai", model = "lead" }
        subagent = { provider = "gemini", model = "Neon" }
    "#,
    )
    .unwrap()
}

#[test]
fn ag_legacy_pair_preserves_chat_key_and_effort() {
    let settings = legacy();
    let pair = &settings.pairs[0];
    let saved: Selection = serde_json::from_value(serde_json::json!({
        "pair":pair, "previous":pair.coordinator, "effort":"high"
    }))
    .unwrap();
    assert_eq!(saved.effort, Some(ReasoningEffort::High));
    assert_eq!(settings.team_by_key(pair.key()), Some(saved.team.clone()));
    assert_eq!(
        settings.preferred_team("gemini").unwrap(),
        Some(saved.team.clone())
    );
    assert_eq!(saved.team.subagents[0].capability, Capability::Balanced);
    assert_eq!(saved.team.subagents[0].target.reasoning_effort, None);
    assert!(saved.team.name.is_empty());
}

#[test]
fn ag_teams_accept_omitted_and_blank_names_but_reject_duplicate_names() {
    let mut config: Delegation = toml::from_str(
        r#"
        [[teams]]
        id = "first"
        coordinator = { provider = "openai", model = "lead" }
        subagents = [{ id = "worker", capability = "balanced", target = { provider = "work", model = "worker" } }]

        [[teams]]
        id = "second"
        name = "  "
        coordinator = { provider = "openai", model = "lead" }
        subagents = [{ id = "worker", capability = "balanced", target = { provider = "work", model = "worker" } }]
        "#,
    )
    .unwrap();
    assert!(config.teams[0].name.is_empty());
    config.validate_teams().unwrap();
    let readback: Delegation = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
    assert_eq!(readback, config);

    config.teams[0].name = "  Code Review".into();
    config.teams[1].name = "code review ".into();
    assert_eq!(
        config.validate_teams(),
        Err("Choose a unique team name.".into())
    );
}

#[test]
fn ag_team_preferences_survive_reordering_and_explicit_overrides() {
    let mut settings = legacy();
    settings.pairs.push(settings.pairs[0].clone());
    let mut config = settings.normalized();
    config.validate_teams().unwrap();
    assert!(config.teams.iter().all(|team| team.name.is_empty()));
    assert_eq!(config.teams[0].key(), settings.pairs[0].key());
    assert_eq!(config.teams[1].id, format!("{}-2", config.teams[0].id));
    let first = config.teams[0].id.clone();
    let key = config.teams[0].key();
    config
        .provider_overrides
        .insert("gemini".into(), first.clone());
    config
        .provider_overrides
        .insert("work".into(), first.clone());
    config.teams[0].name = "Everyday".into();
    config.teams[0].subagents[0].target.reasoning_effort = Some(ReasoningEffort::High);
    config.teams.reverse();
    assert_eq!(config.preferred_team("openai").unwrap().unwrap().id, first);
    config.default_team = Some(config.teams[0].id.clone());
    let reopened: Delegation = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
    assert_eq!(
        reopened.preferred_team("openai").unwrap(),
        Some(config.teams[0].clone())
    );
    for account in ["gemini", "work"] {
        assert_eq!(
            reopened.preferred_team(account).unwrap(),
            reopened.team_by_key(key)
        );
    }
    assert_eq!(reopened.team_by_key(key).unwrap(), config.teams[1]);
}

#[test]
fn ag_invalid_team_never_silently_replaces_a_missing_preference() {
    let mut settings = legacy().normalized();
    settings
        .provider_overrides
        .insert("work".into(), "deleted".into());
    assert!(settings.preferred_team("work").is_err());
    assert!(settings.validate_teams().is_err());
    settings.provider_overrides.clear();
    let mut other = settings.teams[0].subagents[0].clone();
    other.capability = Capability::Deep;
    settings.teams[0].subagents.push(other);
    assert!(settings.validate_teams().is_err());
    settings.teams[0].subagents[1].id = "deep".into();
    settings.validate_teams().unwrap();
    settings.teams[0].subagents.clear();
    assert!(settings.validate_teams().is_err());
}
