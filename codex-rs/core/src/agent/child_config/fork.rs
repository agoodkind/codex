//! [ag] Resolve a subagent account without changing the parent thread.

use super::*;
use codex_child_policy::account;
use codex_child_policy::account::Preference;
use codex_config::config_toml::SubagentModelMode;
use codex_config::config_toml::delegation::Member;
use codex_config::config_toml::delegation::TeamTarget;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use codex_models_manager::manager::SharedModelsManager;
use std::sync::Arc;

pub(crate) fn forced(config: &Config) -> bool {
    config
        .subagent_model
        .as_ref()
        .is_some_and(|choice| choice.mode == SubagentModelMode::Force)
}

#[derive(Clone, Copy)]
pub(crate) enum SpawnRoute {
    Plaintext,
    Native,
    Shared,
}

pub(crate) fn team_members(config: &Config, route: SpawnRoute) -> impl Iterator<Item = &Member> {
    config
        .active_team
        .iter()
        .flat_map(|team| &team.roster.subagents)
        .filter(move |member| {
            let provider = &member.target.provider;
            let shared =
                provider != &config.model_provider_id || config.model_provider.env_key.is_some();
            let visible = match route {
                SpawnRoute::Plaintext => true,
                SpawnRoute::Native => !shared,
                SpawnRoute::Shared => shared,
            };
            visible
                && eligible(config, provider)
                && config.model_providers[provider].api_key().is_ok()
        })
}

fn team_target<'a>(
    config: &'a Config,
    selection: &ModelSelection<'_>,
) -> Result<Option<&'a TeamTarget>, String> {
    let route = selection.route;
    let member = selection.team_member;
    if config.active_team.is_none() {
        if member.is_some() {
            return Err("team_member requires an active Agent Team.".to_owned());
        }
        return Ok(None);
    }
    // Native V2 accepts the provider's model and effort fields. Resolve them only
    // against eligible saved members and use the saved target for child creation.
    if matches!(route, SpawnRoute::Native) && member.is_none() && selection.provider.is_none() {
        let mut targets = team_members(config, route)
            .map(|member| &member.target)
            .filter(|target| {
                selection.model.is_none_or(|model| model == target.model)
                    && selection
                        .effort
                        .as_ref()
                        .is_none_or(|effort| target.reasoning_effort.as_ref() == Some(effort))
            });
        let Some(target) = targets.next() else {
            return Err(
                "Choose an available team model and its configured reasoning effort.".into(),
            );
        };
        if targets.any(|other| other != target) {
            return Err("Specify the team model and its reasoning effort.".into());
        }
        return Ok(Some(target));
    }
    if selection.model.is_some() || selection.provider.is_some() || selection.effort.is_some() {
        return Err(
            "Use team_member to select the provider, model, and reasoning effort.".to_owned(),
        );
    }
    let mut members = team_members(config, route);
    let member = if let Some(id) = member {
        members.find(|member| member.id == id).ok_or_else(|| {
            format!("Agent Team member `{id}` is unavailable for this spawn tool. Choose a listed team_member.")
        })?
    } else {
        let member = members.next().ok_or_else(|| {
            "This spawn tool cannot use any member of the active Agent Team.".to_owned()
        })?;
        if members.next().is_some() {
            return Err("Specify team_member to choose an Agent Team member.".to_owned());
        }
        member
    };
    Ok(Some(&member.target))
}

pub(crate) struct ModelSelection<'a> {
    pub(crate) route: SpawnRoute,
    pub(crate) team_member: Option<&'a str>,
    pub(crate) provider: Option<&'a str>,
    pub(crate) model: Option<&'a str>,
    pub(crate) effort: Option<ReasoningEffort>,
}

pub(crate) struct PreparedModel {
    pub(crate) catalog: SharedModelsManager,
    pub(crate) overrides: Option<(String, Option<ReasoningEffort>)>,
}

pub(crate) async fn prepare_model(
    session: &Session,
    step: &StepContext,
    config: &mut Config,
    selection: ModelSelection<'_>,
) -> Result<PreparedModel, String> {
    let turn = &step.turn;
    let target = team_target(&turn.config, &selection)?;
    let (model, effort) = if let Some(target) = target {
        select_account(config, &target.provider)?;
        (Some(target.model.as_str()), target.reasoning_effort.clone())
    } else {
        (
            select(config, turn, selection.provider, selection.model)?,
            selection.effort,
        )
    };
    let catalog = catalog(session, turn, config)?;
    let overrides =
        resolve_spawn_agent_model_overrides(&catalog, step, config, model, effort).await?;
    Ok(PreparedModel { catalog, overrides })
}

pub(super) fn default_effort(config: &Config) -> Option<ReasoningEffort> {
    if config.active_team.is_some() {
        return None;
    }
    config.agent_default_subagent_reasoning_effort.clone()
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
    account::provider_eligible(
        allowed(config, id),
        id == config.model_provider_id,
        id == OPENAI_PROVIDER_ID,
        || config.model_providers[id].env_key.is_some(),
    )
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

fn unavailable(id: &str) -> String {
    format!("Subagent provider `{id}` is unavailable. Choose an allowed account in /config.")
}

pub(crate) fn select_account(config: &mut Config, id: &str) -> Result<(), String> {
    if id == config.model_provider_id {
        return Ok(());
    }
    if !allowed(config, id) {
        return Err(unavailable(id));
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
    let preference = turn.config.subagent_model.as_ref().map(|choice| {
        let provider = choice.provider.as_str();
        let model = choice.model.as_str();
        match choice.mode {
            SubagentModelMode::Prefer => Preference::Prefer,
            SubagentModelMode::Default => Preference::Default { provider, model },
            SubagentModelMode::Force => Preference::Force { provider, model },
        }
    });
    let selection = account::select(preference, provider, model)?;
    if let Some(id) = selection.provider {
        if !eligible(config, id) {
            return Err(unavailable(id));
        }
        select_account(config, id)?;
        config
            .model_provider
            .api_key()
            .map_err(|err| err.to_string())?;
    }
    Ok(selection.model)
}

pub(crate) fn catalog(
    session: &Session,
    turn: &TurnContext,
    config: &Config,
) -> Result<SharedModelsManager, String> {
    if account::reuses_catalog(&config.model_provider_id, &turn.config.model_provider_id) {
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
