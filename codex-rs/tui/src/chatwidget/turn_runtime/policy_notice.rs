use super::*;
use crate::daybreak::Notice;
use codex_protocol::openai_models::DaybreakAvailability;

impl ChatWidget {
    pub(super) fn catalog_policy_notice(&self, notice: Notice) -> Notice {
        if notice != Notice::Apply || self.model_catalog.provider_may_have_changed() {
            return notice;
        }
        let selected = self.selected_model();
        let programs = self
            .model_catalog
            .models()
            .iter()
            .find(|entry| entry.model == selected)
            .and_then(|entry| entry.available_access_programs.as_ref());
        if programs
            .is_some_and(|p| p.daybreak_availability == DaybreakAvailability::UnavailableForModel)
        {
            return Notice::Unavailable;
        }
        notice
    }

    pub(super) fn show_policy_notice(&mut self, notice: Notice) {
        let mut cell = history_cell::new_cyber_policy_error_event(notice.clone());
        if !matches!(notice, Notice::SwitchModel(_) | Notice::Disabled)
            && self.config.feedback_enabled
            && !self.thread_usage.replaying_turn_completion
            && !self.blocks_direct_input
            && !self.is_read_only_view()
        {
            let explanation = cell.explanation.get_or_insert_with(String::new);
            if !explanation.is_empty() {
                explanation.push(' ');
            }
            explanation.push_str(
                "Report a possible false positive with /feedback. Select “safety check”.",
            );
        }
        self.add_to_history(cell);
    }
}
