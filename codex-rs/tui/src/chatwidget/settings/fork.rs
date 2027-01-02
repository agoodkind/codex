//! [ag] Fork additions to `settings`.

use super::*;

impl ChatWidget {
    pub(in crate::chatwidget) fn delegation_cycle_mode(&self) -> Option<ModeKind> {
        let config = &self.local_settings.delegation;
        (!config.teams.is_empty() || !config.pairs.is_empty()).then(|| self.coordination_choice())
    }

    pub(in crate::chatwidget) fn delegation_team_name(&self, mode: ModeKind) -> Option<&str> {
        let selection = self.fork.delegation_pair.as_deref()?;
        let name = selection.team.name.trim();
        (mode.pair_key() == Some(selection.team.key()) && !name.is_empty()).then_some(name)
    }

    pub(in crate::chatwidget) fn shows_goal_status(
        &self,
        mode: Option<&CollaborationModeIndicator>,
    ) -> bool {
        mode.is_none()
            || (matches!(mode, Some(CollaborationModeIndicator::Delegation(_)))
                && self.config.features.enabled(Feature::Goals)
                && self.current_goal_status.is_some())
    }

    pub(in crate::chatwidget) fn apply_provider_reasoning(&self, mask: &mut CollaborationModeMask) {
        let Some(mode) = mask.mode else { return };
        if mode != ModeKind::Plan && self.active_mode_kind() != ModeKind::Plan {
            return;
        }
        let model = mask
            .model
            .as_deref()
            .unwrap_or_else(|| self.current_model());
        let configured = self
            .local_settings
            .provider_reasoning
            .effort(&self.config.model_provider_id, model, mode)
            .filter(|effort| {
                self.model_catalog.models().iter().any(|preset| {
                    preset.model == model
                        && preset
                            .supported_reasoning_efforts
                            .iter()
                            .any(|level| &level.effort == *effort)
                })
            });
        if let Some(effort) = configured {
            mask.reasoning_effort = Some(Some(effort.clone()));
        } else if mode == ModeKind::Plan
            && let Some(effort) = self.config.plan_mode_reasoning_effort.clone()
        {
            mask.reasoning_effort = Some(Some(effort));
        }
    }

    pub(crate) fn finish_mode_switch(&mut self, mode: ModeKind, result: color_eyre::Result<()>) {
        let accepted = result.is_ok();
        codex_turn_stream::lifecycle::settle_mode(
            &mut self.turn_lifecycle.fork.pending_mode,
            &mode,
        );
        if let Err(error) = result {
            self.cancel_startup_submission();
            self.add_error_message(format!(
                "Could not switch to {} mode. {error}",
                mode.display_name()
            ));
        } else if self.active_mode_kind() != mode
            && let Some(mask) = collaboration_modes::mask_for_kind(&self.model_catalog, mode)
        {
            self.set_collaboration_mask(mask);
        }
        self.finish_startup_mode_switch(accepted);
        if self.turn_lifecycle.fork.pending_mode.is_none()
            && let Some(mut message) = self.input_queue.pending_plan_message.take()
        {
            if accepted && mode == ModeKind::Plan {
                self.submit_inline_plan(message);
            } else {
                message.prepend_prefix("/plan ");
                self.restore_user_message_to_composer(message);
            }
        }
        self.update_collaboration_mode_indicator();
        self.request_redraw();
    }
}
