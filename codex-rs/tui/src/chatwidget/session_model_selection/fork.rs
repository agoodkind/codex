//! [ag] Fork additions to `session_model_selection`.

use super::*;

use codex_protocol::openai_models::ModelAccessPrograms;
impl ChatWidget {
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
