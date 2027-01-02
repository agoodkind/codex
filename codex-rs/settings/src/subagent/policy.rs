//! [ag] Validate team edits and preserve the original chat selection across team changes.
use super::Draft;
use super::ROSTER_ROW;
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

pub fn team_name_error(config: &Delegation, id: &str, name: &str) -> Option<&'static str> {
    let name = name.trim();
    if name.chars().any(char::is_control) {
        return Some("Enter a team name on one line.");
    }
    if name.is_empty() {
        return None;
    }
    let normalized = name.to_lowercase();
    config
        .teams
        .iter()
        .any(|team| team.id != id && team.name.trim().to_lowercase() == normalized)
        .then_some("Choose a unique team name.")
}

pub fn team_save_issue(config: &Delegation, draft: &Draft) -> Option<(usize, &'static str)> {
    let team = &draft.team;
    if let Some(reason) = team_name_error(config, &team.id, &team.name) {
        return Some((0, reason));
    }
    if !team.coordinator.is_configured() {
        return Some((1, "Choose a coordinator before saving the team."));
    }
    if team.subagents.is_empty() {
        return Some((
            ROSTER_ROW,
            "Add at least one subagent before saving the team.",
        ));
    }
    team.subagents
        .iter()
        .any(|member| !member.target.is_configured())
        .then_some((ROSTER_ROW, "Choose a model for each subagent."))
}

pub fn stage_save(config: &mut Delegation, draft: &Draft) -> Result<Team> {
    if let Some((_, reason)) = team_save_issue(config, draft) {
        return Err(eyre!(reason));
    }
    let mut team = draft.team.clone();
    team.name = team.name.trim().to_owned();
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
        *existing = team.clone();
        return Ok(team);
    }
    if config.teams.is_empty() {
        config.default_team = Some(team.id.clone());
    }
    config.teams.push(team.clone());
    Ok(team)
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub(super) team: Team,
    pub(super) default_team: Option<Team>,
    pub(super) replacement: Option<Team>,
    pub(super) overrides: Vec<String>,
}

fn check_saved_team(config: &Delegation, team: &Team) -> Result<()> {
    let saved = config
        .teams
        .iter()
        .find(|saved| saved.id == team.id)
        .ok_or_else(|| eyre!("This team was deleted. Reopen Agent Teams."))?;
    ensure!(
        saved == team,
        "This team changed. Reopen the team to edit the latest version."
    );
    Ok(())
}

pub(super) fn saved_team_for_deletion<'a>(
    config: &Delegation,
    draft: &'a Draft,
) -> Result<&'a Team> {
    let team = draft
        .original
        .as_ref()
        .ok_or_else(|| eyre!("Save this team before deleting it."))?;
    check_saved_team(config, team)?;
    Ok(team)
}

pub(super) fn prepare_deletion(
    config: &Delegation,
    team: &Team,
    replacement_id: Option<&str>,
) -> Result<Deletion> {
    check_saved_team(config, team)?;
    let default = config
        .default_team
        .as_ref()
        .and_then(|id| config.teams.iter().find(|saved| &saved.id == id));
    let replacement = if default == Some(team) && config.teams.len() > 1 {
        let replacement = config
            .teams
            .iter()
            .find(|saved| saved.id != team.id && Some(saved.id.as_str()) == replacement_id)
            .ok_or_else(|| eyre!("Choose another saved team as the global default."))?;
        Some(replacement.clone())
    } else {
        ensure!(
            replacement_id.is_none(),
            "The global default changed. Review the latest settings and try again."
        );
        None
    };
    let overrides = config
        .provider_overrides
        .iter()
        .filter(|(_, id)| *id == &team.id)
        .map(|(provider, _)| provider.clone())
        .collect();
    Ok(Deletion {
        team: team.clone(),
        default_team: default.cloned(),
        replacement,
        overrides,
    })
}

pub fn stage_delete(config: &mut Delegation, deletion: &Deletion) -> Result<()> {
    let replacement_id = deletion.replacement.as_ref().map(|team| team.id.as_str());
    let current = prepare_deletion(config, &deletion.team, replacement_id)?;
    ensure!(
        &current == deletion,
        "Team preferences changed. Review the latest settings and confirm the deletion again."
    );
    let id = &deletion.team.id;
    if config.default_team.as_ref() == Some(id) {
        config.default_team = current.replacement.map(|team| team.id);
    }
    config.provider_overrides.retain(|_, team| team != id);
    config.teams.retain(|team| &team.id != id);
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
