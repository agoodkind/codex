//! [ag] Resolve model and mode changes before core publishes request settings.

use codex_protocol::config_types::ModeKind;
use codex_protocol::openai_models::CatalogModel;
use codex_protocol::openai_models::MODEL_SPECIALTY_CYBER;
use codex_protocol::openai_models::ModelOrigin;
use codex_protocol::openai_models::ReasoningEffort;

#[cfg(test)]
mod tests;

pub fn check_provider(changed: bool, has_settings: bool) -> Result<(), &'static str> {
    if changed && !has_settings {
        return Err("The chat provider changed. Select the provider and model together.");
    }
    Ok(())
}

pub fn changes_model(
    provider_changed: bool,
    old: &str,
    new: &str,
    saved_intent: impl FnOnce() -> bool,
) -> Result<bool, &'static str> {
    let changed = provider_changed || new != old;
    if changed && saved_intent() {
        return Err("Change the model on the next turn when using a saved Daybreak choice.");
    }
    Ok(changed)
}

/// A switch back to an earlier model must preserve restrictions from both selections.
pub fn preserve_restrictions(
    destination: &mut CatalogModel,
    original: &CatalogModel,
    current: &CatalogModel,
) -> Result<(), &'static str> {
    for previous in [original, current] {
        if previous.origin == ModelOrigin::Synthetic || destination.origin == ModelOrigin::Synthetic
        {
            return Err("Select a model with a complete catalog entry.");
        }
        let cyber = Some(MODEL_SPECIALTY_CYBER);
        if (previous.model_specialty.as_deref() == cyber)
            != (destination.model_specialty.as_deref() == cyber)
            || previous.guardian != destination.guardian
            || previous.auto_review_model_override != destination.auto_review_model_override
        {
            return Err(
                "This model requires a different approval policy. Select it after the turn finishes.",
            );
        }
        destination.node_repl_disabled |= previous.node_repl_disabled;
        destination.node_repl_auto_review_required |= previous.computer_use_review_required();
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
pub struct Sampling<'a> {
    pub effort: Option<ReasoningEffort>,
    pub tier: Option<&'a str>,
}

#[derive(Default)]
pub struct RequestChanges {
    pub model: bool,
    pub mode: bool,
    pub subagent: bool,
    pub requested_tier: bool,
}

impl Sampling<'_> {
    pub fn requires_restart(
        &self,
        current: &Self,
        changes: RequestChanges,
    ) -> Result<bool, &'static str> {
        if changes.requested_tier && self.tier.is_none() {
            return Err("The selected model does not support this speed.");
        }
        Ok(changes.model || changes.mode || changes.subagent || self != current)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeTransition {
    EnterPlan,
    LeavePlan,
    Switch,
}

impl ModeTransition {
    pub fn between(previous: ModeKind, next: ModeKind) -> Option<Self> {
        if previous == next {
            return None;
        }
        if next == ModeKind::Plan {
            return Some(Self::EnterPlan);
        }
        if previous == ModeKind::Plan {
            return Some(Self::LeavePlan);
        }
        Some(Self::Switch)
    }

    pub fn efforts(
        self,
        preset: Option<Option<ReasoningEffort>>,
        plan_override: Option<ReasoningEffort>,
        saved: impl FnOnce() -> SavedEfforts,
    ) -> EffortOverrides {
        match self {
            Self::EnterPlan => EffortOverrides::shared(plan_override.map(Some).or(preset)),
            Self::LeavePlan => saved().restore(),
            Self::Switch => EffortOverrides::shared(preset),
        }
    }
}

pub struct SavedEfforts {
    pub configured: Option<ReasoningEffort>,
    pub chat: Option<Option<ReasoningEffort>>,
    pub live: Option<Option<ReasoningEffort>>,
}

impl SavedEfforts {
    /// A saved empty choice clears the default. An absent choice inherits it.
    fn restore(self) -> EffortOverrides {
        let chat = self.chat.unwrap_or(self.configured);
        let live = self.live.unwrap_or_else(|| chat.clone());
        EffortOverrides {
            chat: Some(chat),
            live: Some(live),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct EffortOverrides {
    pub chat: Option<Option<ReasoningEffort>>,
    pub live: Option<Option<ReasoningEffort>>,
}

impl EffortOverrides {
    fn shared(effort: Option<Option<ReasoningEffort>>) -> Self {
        Self {
            chat: effort.clone(),
            live: effort,
        }
    }

    pub fn with_provider_defaults(
        mut self,
        chat: Option<ReasoningEffort>,
        live: Option<ReasoningEffort>,
    ) -> Self {
        if let Some(effort) = chat {
            self.chat = Some(Some(effort));
        }
        if let Some(effort) = live {
            self.live = Some(Some(effort));
        }
        self
    }
}

pub fn validate_mode_actor(
    agent: bool,
    mode: codex_protocol::config_types::ModeKind,
) -> Result<(), &'static str> {
    if agent && mode != codex_protocol::config_types::ModeKind::Plan {
        return Err("Only the operator can leave Plan mode.");
    }
    Ok(())
}

pub fn validate_mode_execution(
    current_execution: bool,
    mode_changed: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    if !current_execution || mode_changed() {
        return Err("The operator changed modes. Follow the current mode.");
    }
    Ok(())
}

pub fn validate_replacement_settings(
    settings_current: bool,
    retry_in_progress: impl FnOnce() -> bool,
) -> Result<(), &'static str> {
    if !settings_current || retry_in_progress() {
        return Err("The turn settings changed. Select the model again.");
    }
    Ok(())
}

pub fn validate_replacement_generation(same_generation: bool, finishing: bool) -> bool {
    same_generation && !finishing
}
