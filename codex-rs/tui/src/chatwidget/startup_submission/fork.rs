//! [ag] Fork additions to `startup_submission`.

use super::*;

// [ag] A protected view can delay the draft beyond the session configuration event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::chatwidget) enum StartupMode {
    #[default]
    Unchanged,
    ReadingKeys,
    Cycle(usize),
    Switching,
    Rejected,
}

impl ChatWidget {
    pub(crate) fn defer_prompt_for_startup_mode(&mut self) {
        if self.initial_user_message.is_some() {
            self.input_queue.startup_mode = StartupMode::ReadingKeys;
        }
    }

    pub(crate) fn finish_startup_mode_input(&mut self, presses: usize) {
        let deferred = self.input_queue.startup_mode == StartupMode::ReadingKeys;
        if deferred {
            self.input_queue.startup_mode = StartupMode::Unchanged;
        }
        if presses > 0 {
            self.stage_startup_mode(presses);
        }
        if deferred {
            self.submit_initial_user_message_if_pending();
        }
    }

    pub(crate) fn toggle_startup_mode(&mut self) {
        self.stage_startup_mode(1);
    }

    fn stage_startup_mode(&mut self, presses: usize) {
        let previous = match self.input_queue.startup_mode {
            StartupMode::Cycle(count) => count,
            _ => 0,
        };
        self.input_queue.startup_mode = StartupMode::Cycle(previous + presses);
        if self.is_session_configured() {
            self.apply_startup_mode();
        } else {
            self.refresh_startup_hint();
        }
    }

    pub(in crate::chatwidget) fn apply_preferred_startup_mode(&mut self) {
        use codex_config::config_toml::delegation::StartupMode as Preferred;
        if self.blocks_direct_input
            || self.read_only_history
            || self.is_read_only_view()
            || self.active_mode_kind() != ModeKind::Default
        {
            return;
        }
        match self.local_settings.tui.startup_mode {
            Preferred::Default => {}
            Preferred::Plan => {
                if let Some(mask) = collaboration_modes::plan_mask(&self.model_catalog) {
                    self.set_collaboration_mask_direct(mask);
                } else {
                    self.reject_startup_mode();
                    self.add_error_message("This server does not offer Plan mode. Choose another startup mode in /config.".into());
                }
            }
            Preferred::Delegation => {
                if matches!(self.input_queue.startup_mode, StartupMode::Cycle(_)) {
                    return;
                }
                let Some(mode) = self.delegation_cycle_mode() else {
                    return;
                };
                self.input_queue.startup_mode = StartupMode::Switching;
                self.request_pair_action(codex_settings::subagent::Action::Switch(mode));
            }
        }
    }

    pub(in crate::chatwidget) fn apply_startup_mode(&mut self) {
        let StartupMode::Cycle(presses) = self.input_queue.startup_mode else {
            return;
        };
        self.input_queue.startup_mode = StartupMode::Unchanged;
        self.refresh_startup_hint();
        let Some(target) = codex_settings::cycle_mode(self.active_mode_kind(), presses, |mode| {
            collaboration_modes::next_mask(&self.model_catalog, mode, self.delegation_cycle_mode())
                .and_then(|mask| mask.mode)
        }) else {
            self.reject_startup_mode();
            self.add_error_message(
                "The server did not offer collaboration modes. Check the mode before submitting."
                    .into(),
            );
            return;
        };
        if target == self.active_mode_kind() {
            return;
        }
        if !self.blocks_direct_input
            && !self.read_only_history
            && !self.is_read_only_view()
            && let Some(mask) = collaboration_modes::mask_for_kind(&self.model_catalog, target)
        {
            let switches_team = target.is_delegation() != self.active_mode_kind().is_delegation();
            self.set_collaboration_mask_from_user_action(mask);
            if switches_team || self.turn_lifecycle.fork.pending_mode.is_some() {
                self.input_queue.startup_mode = StartupMode::Switching;
            } else if self.active_mode_kind() != target {
                self.reject_startup_mode();
            }
            return;
        }

        self.reject_startup_mode();
        self.add_error_message(format!(
            "Cannot switch to {} mode in this chat. Check the mode before submitting.",
            target.display_name()
        ));
    }

    pub(crate) fn finish_startup_mode_switch(&mut self, accepted: bool) {
        if self.input_queue.startup_mode != StartupMode::Switching {
            return;
        }
        if !accepted {
            self.reject_startup_mode();
        } else if self.turn_lifecycle.fork.pending_mode.is_none() {
            self.input_queue.startup_mode = StartupMode::Unchanged;
            self.submit_initial_user_message_if_pending();
        }
    }

    pub(in crate::chatwidget) fn reject_startup_mode(&mut self) {
        self.input_queue.startup_mode = StartupMode::Rejected;
        self.cancel_startup_submission();
        self.input_queue.recovered_queue |= self.input_queue.has_queued_follow_up_messages();
        if let Some(message) = self.initial_user_message.take() {
            self.restore_user_message_to_composer(message);
        }
    }

    pub(in crate::chatwidget) fn refresh_startup_hint(&mut self) {
        if self.input_queue.startup_submission.is_some() {
            self.show_startup_submission_hint();
        } else if matches!(self.input_queue.startup_mode, StartupMode::Cycle(_)) {
            self.bottom_pane.set_footer_hint_override(Some(vec![(
                "Mode switch pending".into(),
                String::new(),
            )]));
        } else {
            self.bottom_pane.set_footer_hint_override(None);
        }
    }
}
