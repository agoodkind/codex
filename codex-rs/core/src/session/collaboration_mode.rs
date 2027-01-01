//! [ag] Apply a collaboration mode to the next request and to later turns in this chat.

use super::new_submission_id;
use super::session::Session;
use super::step_context::StepContext;
use super::thread_settings;
use super::turn_context::TurnContext;
use codex_protocol::config_types::CollaborationMode;
use codex_protocol::config_types::ModeKind;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::openai_models::ReasoningEffort;
use codex_provider_request::ReasoningLevels;
use codex_provider_request::switching::restore_efforts;
use std::sync::Arc;

#[cfg(test)]
mod tests;

struct ConfirmPlanReentry;
struct DefaultEffort(Option<ReasoningEffort>);

impl Session {
    pub(crate) fn require_plan_reentry_confirmation(&self) {
        self.services
            .thread_extension_data
            .insert(ConfirmPlanReentry);
    }

    /// An idle operator switch can precede the start request for an approved plan.
    pub(super) fn remember_mode_change(&self, previous: &CollaborationMode, mode: ModeKind) {
        if previous.mode == mode {
            return;
        }
        let data = &self.services.thread_extension_data;
        if mode == ModeKind::Plan {
            data.remove::<ConfirmPlanReentry>();
            data.insert(DefaultEffort(previous.reasoning_effort()));
        } else {
            self.require_plan_reentry_confirmation();
        }
    }

    pub(super) fn apply_plan_reentry_preference(&self, turn: &TurnContext) {
        if let Some(preference) = self
            .services
            .thread_extension_data
            .remove::<ConfirmPlanReentry>()
        {
            turn.extension_data.insert_arc(preference);
        }
    }

    pub(crate) async fn plan_reentry_requires_confirmation(&self, turn_id: &str) -> bool {
        self.live_turn_settings(turn_id)
            .await
            .is_some_and(|target| {
                target
                    .turn
                    .extension_data
                    .get::<ConfirmPlanReentry>()
                    .is_some()
            })
    }

    #[expect(
        clippy::await_holding_invalid_type,
        reason = "publish the thread and live settings under the same locks as step capture"
    )]
    pub(crate) async fn switch_collaboration_mode(
        &self,
        expected_turn_id: &str,
        mode: ModeKind,
        agent_step: Option<&StepContext>,
    ) -> CodexResult<()> {
        if agent_step.is_some() && mode != ModeKind::Plan {
            return Err(CodexErr::InvalidRequest(
                "Only the operator can leave Plan mode.".into(),
            ));
        }
        let _guard = thread_settings::acquire_persistence_lock(self).await;
        let mut active = self.active_turn.lock().await;
        let running = active
            .as_mut()
            .and_then(|active| active.running_mut())
            .filter(|task| !task.cancellation_token.is_cancelled())
            .filter(|task| task.turn_context.sub_id == expected_turn_id)
            .ok_or_else(|| CodexErr::InvalidRequest("This turn is no longer active.".into()))?;
        let turn = &running.turn_context;
        if let Some(step) = agent_step
            && (!Arc::ptr_eq(&step.turn, turn) || step.collaboration_mode_changed())
        {
            return Err(CodexErr::InvalidRequest(
                "The operator changed modes. Follow the current mode.".into(),
            ));
        }
        let current = turn.next_step_settings();
        let live = current.selected_collaboration_mode();
        if live.mode == mode {
            return Ok(());
        }
        let mut mask = turn
            .models_manager
            .list_collaboration_modes()
            .into_iter()
            .find(|mask| mask.mode == Some(mode.preset()))
            .ok_or_else(|| {
                CodexErr::InvalidRequest(format!("{} mode is unavailable.", mode.display_name()))
            })?;
        // Each settings owner keeps its own model, including a turn-only override.
        mask.mode = Some(mode);
        mask.model = None;
        let mut state = self.state.lock().await;
        let config = &mut state.session_configuration;
        let chat = &config.step_settings.collaboration_mode;
        let thread_data = &self.services.thread_extension_data;
        let mut live_mask = mask.clone();
        match mode {
            ModeKind::Plan => {
                if let Some(effort) = &config.original_config_do_not_use.plan_mode_reasoning_effort
                {
                    mask.reasoning_effort = Some(Some(effort.clone()));
                }
                live_mask
                    .reasoning_effort
                    .clone_from(&mask.reasoning_effort);
                turn.extension_data
                    .insert(DefaultEffort(live.reasoning_effort()));
                self.remember_mode_change(chat, mode);
            }
            _ if live.mode == ModeKind::Plan => {
                let (chat_effort, live_effort) = restore_efforts(
                    config
                        .original_config_do_not_use
                        .model_reasoning_effort
                        .clone(),
                    thread_data
                        .get::<DefaultEffort>()
                        .map(|effort| effort.0.clone()),
                    turn.extension_data
                        .get::<DefaultEffort>()
                        .map(|effort| effort.0.clone()),
                );
                mask.reasoning_effort = Some(chat_effort);
                live_mask.reasoning_effort = Some(live_effort);
                turn.extension_data.insert(ConfirmPlanReentry);
            }
            _ => self.remember_mode_change(chat, mode),
        }
        let source = &config.original_config_do_not_use;
        let configured = |model: &str| {
            source
                .provider_reasoning
                .effort(&source.model_provider_id, model, mode)
                .filter(|effort| {
                    ReasoningLevels::from(current.model_info.model.as_ref()).supports(effort)
                })
                .cloned()
        };
        if let Some(effort) = configured(chat.model()) {
            mask.reasoning_effort = Some(Some(effort));
        }
        if let Some(effort) = configured(live.model()) {
            live_mask.reasoning_effort = Some(Some(effort));
        }
        let notify = !self.services.extensions.config_contributors().is_empty();
        let before = notify.then(|| Self::build_effective_session_config(config));
        let selected = Arc::make_mut(&mut config.step_settings);
        selected.collaboration_mode = selected.collaboration_mode.apply_mask(&mask);
        selected.effort_before_override = None;
        super::turn_context::publish_next_step_settings(
            running,
            current.with_mode(live.apply_mask(&live_mask)),
        );
        let after = notify.then(|| Self::build_effective_session_config(config));
        let snapshot = config.thread_settings_snapshot(&config.environments);
        drop(state);
        drop(active);
        self.emit_config_changed_contributors(before.as_ref(), after.as_ref());
        thread_settings::emit_applied(self, new_submission_id(), snapshot).await;
        Ok(())
    }
}
