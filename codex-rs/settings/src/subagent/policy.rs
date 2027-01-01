//! [ag] Validate team edits and preserve the original chat selection across team changes.
use super::Draft;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Target;
use codex_config::config_toml::delegation::Team;
use codex_config::config_toml::delegation::TeamTarget;
use codex_protocol::openai_models::ModelPreset;
use codex_protocol::openai_models::ReasoningEffort;
use codex_protocol::protocol::MultiAgentVersion;
use color_eyre::eyre::Result;
use color_eyre::eyre::ensure;
use color_eyre::eyre::eyre;

pub fn stage_save(config: &mut Delegation, draft: &Draft) -> Result<()> {
    let mut team = draft.team.clone();
    team.name = team.name.trim().to_owned();
    ensure!(
        !team.name.is_empty() && !team.name.contains(['\r', '\n', '\t']),
        "Enter a team name on one line."
    );
    ensure!(
        !team.subagents.is_empty(),
        "Add at least one subagent before saving the team."
    );
    if let Some(original) = &draft.original {
        let existing = config
            .teams
            .iter_mut()
            .find(|existing| existing.id == team.id)
            .ok_or_else(|| eyre!("This team was deleted. Reopen Agent Teams."))?;
        ensure!(
            &*existing == original,
            "This team changed. Reopen the team to edit the latest version."
        );
        *existing = team;
        return Ok(());
    }
    if config.teams.is_empty() {
        config.default_team = Some(team.id.clone());
    }
    config.teams.push(team);
    Ok(())
}

pub fn stage_move(config: &mut Delegation, id: &str, down: bool) -> Result<usize> {
    let index = config
        .teams
        .iter()
        .position(|team| team.id == id)
        .ok_or_else(|| eyre!("This team was deleted. Reopen Agent Teams."))?;
    let destination = if down {
        index.checked_add(1)
    } else {
        index.checked_sub(1)
    }
    .filter(|destination| *destination < config.teams.len())
    .ok_or_else(|| eyre!("This team cannot move in that direction."))?;
    config.teams.swap(index, destination);
    Ok(destination)
}

pub fn stage_delete(config: &mut Delegation, id: &str, replacement: Option<String>) -> Result<()> {
    let index = config
        .teams
        .iter()
        .position(|team| team.id == id)
        .ok_or_else(|| eyre!("This team was deleted. Reopen Agent Teams."))?;
    if config.default_team.as_deref() == Some(id) {
        if config.teams.len() > 1 {
            ensure!(
                replacement
                    .as_deref()
                    .is_some_and(|replacement| replacement != id
                        && config.teams.iter().any(|team| team.id == replacement)),
                "Choose another saved team as the global default."
            );
        }
        config.default_team = replacement;
    }
    config.provider_overrides.retain(|_, team| team != id);
    config.teams.remove(index);
    Ok(())
}

pub fn select_team(team: Team, current: TeamTarget, previous: Option<Selection>) -> Selection {
    if let Some(old) = previous {
        return Selection { team, ..old };
    }
    Selection {
        team,
        previous: Target {
            provider: current.provider,
            model: current.model,
        },
        effort: current.reasoning_effort,
    }
}

pub fn eligible_model(preset: &ModelPreset) -> bool {
    preset.show_in_picker && preset.multi_agent_version != Some(MultiAgentVersion::Disabled)
}

pub fn validate_target(
    target: &TeamTarget,
    models: &[ModelPreset],
) -> Result<Option<ReasoningEffort>> {
    let preset = models
        .iter()
        .find(|preset| preset.model == target.model && eligible_model(preset))
        .ok_or_else(|| {
            eyre!(
                "{} / {} is unavailable. Edit this team.",
                target.provider,
                target.model
            )
        })?;
    let effort = match &target.reasoning_effort {
        Some(effort) => {
            ensure!(
                &preset.default_reasoning_effort == effort
                    || preset
                        .supported_reasoning_efforts
                        .iter()
                        .any(|supported| &supported.effort == effort),
                "{} / {} does not support {} reasoning. Edit this team.",
                target.provider,
                target.model,
                effort.as_str()
            );
            Some(effort.clone())
        }
        None if preset.supported_reasoning_efforts.is_empty() => None,
        None => Some(preset.default_reasoning_effort.clone()),
    };
    Ok(effort)
}
