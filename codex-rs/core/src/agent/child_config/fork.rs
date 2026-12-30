//! [ag] Resolve a subagent account without changing the parent thread.

use super::*;
use codex_config::config_toml::SubagentModelMode;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use codex_models_manager::manager::SharedModelsManager;
use std::sync::Arc;

pub(crate) fn forced(config: &Config) -> bool {
    config
        .subagent_model
        .as_ref()
        .is_some_and(|choice| choice.mode == SubagentModelMode::Force)
}

fn allowed(config: &Config, id: &str) -> bool {
    let layers = &config.config_layer_stack;
    layers
        .required_model_provider()
        .is_none_or(|required| required == id)
        && layers.requirements_toml().allows_model_provider(id)
        && config.model_providers.contains_key(id)
}

fn eligible(config: &Config, id: &str) -> bool {
    allowed(config, id)
        && (id == config.model_provider_id
            || id == OPENAI_PROVIDER_ID
            || config.model_providers[id].env_key.is_some())
}

pub(crate) fn alternatives(config: &Config) -> Vec<&str> {
    let mut ids: Vec<_> = config
        .model_providers
        .keys()
        .map(String::as_str)
        .filter(|id| *id != config.model_provider_id && eligible(config, id))
        .collect();
    ids.sort_unstable();
    ids
}

pub(crate) fn select_account(config: &mut Config, id: &str) -> Result<(), String> {
    if id == config.model_provider_id {
        return Ok(());
    }
    if !allowed(config, id) {
        return Err(format!(
            "Subagent provider `{id}` is unavailable. Choose an allowed account in /config."
        ));
    }
    config.model_provider = config.model_providers[id].clone();
    config.model_provider_id = id.to_owned();
    config.model_catalog = None;
    Ok(())
}

pub(crate) fn select<'a>(
    config: &mut Config,
    turn: &'a TurnContext,
    provider: Option<&str>,
    model: Option<&'a str>,
) -> Result<Option<&'a str>, String> {
    let choice = turn.config.subagent_model.as_ref().filter(|choice| {
        choice.mode == SubagentModelMode::Force
            || (choice.mode == SubagentModelMode::Default && model.is_none() && provider.is_none())
    });
    let (provider, model) = match choice {
        Some(choice) => (Some(choice.provider.as_str()), Some(choice.model.as_str())),
        None => (provider, model),
    };
    if let Some(id) = provider {
        if id.trim().is_empty() || model.is_none_or(|m| m.trim().is_empty()) {
            return Err("Specify both model_provider and model for the subagent.".to_owned());
        }
        if !eligible(config, id) {
            return Err(format!(
                "Subagent provider `{id}` is unavailable. Choose an allowed account in /config."
            ));
        }
        select_account(config, id)?;
        config
            .model_provider
            .api_key()
            .map_err(|err| err.to_string())?;
    }
    Ok(model)
}

pub(crate) fn catalog(
    session: &Session,
    turn: &TurnContext,
    config: &Config,
) -> Result<SharedModelsManager, String> {
    if config.model_provider_id == turn.config.model_provider_id {
        return Ok(Arc::clone(&turn.models_manager));
    }
    let state = session
        .services
        .local_agent_runtime
        .upgrade()
        .map_err(|err| err.to_string())?;
    Ok(state.subagent_catalog(session, config, &turn.originator))
}

pub(crate) async fn models(
    manager: &SharedModelsManager,
    config: &Config,
) -> Result<Vec<ModelPreset>, String> {
    let entries = manager
        .try_model_catalog_with_origins(
            RefreshStrategy::OnlineIfUncached,
            config.http_client_factory(),
        )
        .await
        .map_err(|_| {
            format!(
                "Cannot list models for `{}`. Check the provider settings and credentials.",
                config.model_provider_id
            )
        })?;
    Ok(manager.build_available_models(
        entries
            .into_iter()
            .map(|entry| Arc::unwrap_or_clone(entry.model))
            .collect(),
    ))
}
