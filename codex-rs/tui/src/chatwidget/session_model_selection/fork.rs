//! [ag] Fork additions to `session_model_selection`.

use super::*;

use codex_protocol::openai_models::ModelAccessPrograms;

impl ChatWidget {
    pub(crate) fn switching_active_model(&self) -> bool {
        self.thread_params_mode != crate::ThreadParamsMode::Cloud
            && self.turn_lifecycle.is_running_or_admitted()
    }

    pub(crate) fn model_switch_turn_id(&self) -> Option<&str> {
        self.turn_lifecycle
            .admitted_turn_id
            .as_deref()
            .or_else(|| self.last_turn_id())
    }

    /// Finish the old reply before displaying the selection or the new model's text.
    pub(crate) fn finish_replaced_reply(&mut self) {
        self.flush_answer_and_plan_streams();
        self.on_agent_reasoning_final();
        self.reasoning_header = None;
        self.restore_reasoning_status_header();
    }

    // Apply shortcuts only to this chat after the server accepts the selection.
    pub(in crate::chatwidget) fn select_active_model_settings(
        &self,
        effort: Option<ReasoningEffortConfig>,
        service_tier: Option<String>,
    ) {
        let scoped = self.scope_model_picker_event();
        self.app_event_tx.send(scoped(AppEvent::SelectSessionModel {
            model: self.current_model().to_owned(),
            effort,
            service_tier,
        }));
    }

    // [ag] Apply the side chat policy to each provider's choices without editing the catalog.
    pub(in crate::chatwidget) fn model_for_selection(
        &self,
        mut preset: ModelPreset,
    ) -> Option<ModelPreset> {
        if !self.side_conversation_active() {
            return Some(preset);
        }
        if preset
            .available_access_programs
            .as_ref()
            .is_some_and(ModelAccessPrograms::requires_daybreak)
        {
            return None;
        }
        let efforts = &mut preset.supported_reasoning_efforts;
        let had_efforts = !efforts.is_empty();
        efforts.retain(|option| option.effort != ReasoningEffortConfig::Persistent);
        if had_efforts && efforts.is_empty() {
            return None;
        }
        if preset.default_reasoning_effort == ReasoningEffortConfig::Persistent {
            // Match the effort chosen when a side chat starts.
            preset.default_reasoning_effort = efforts
                .iter()
                .min_by_key(|option| option.effort != ReasoningEffortConfig::Medium)?
                .effort
                .clone();
        }
        Some(preset)
    }
}
