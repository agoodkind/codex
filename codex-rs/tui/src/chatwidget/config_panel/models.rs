use super::ChatWidget;
use super::ConfigEntry;
use crate::app_event::AppEvent;
use crate::config_panel::CONFIG_VIEW_ID;
use crate::config_panel::MODEL_CONFIG_VIEW_ID;

impl ChatWidget {
    pub(in crate::chatwidget) fn open_configuration(&mut self, entry: ConfigEntry) {
        if entry == ConfigEntry::Model && !self.is_session_configured() {
            // The picker reports why selection must wait for startup.
            self.open_model_popup();
            return;
        }
        self.config_panel_reasoning_summary = None;
        self.show_config_panel(entry);
        if !self.workspace_pending() {
            self.app_event_tx
                .send(AppEvent::RefreshConfigReasoningSummary);
        }
    }

    pub(super) fn config_model_label(&self) -> Result<String, &'static str> {
        if self.thread_stream_disconnected || self.statusline_disconnected {
            return Err("Reconnect to change the current model");
        }
        if !self.is_session_configured() {
            return Err("Wait for startup to finish before choosing a model");
        }
        let (model, effort) = self.selected_model_and_effort();
        let name = self.model_display_name_for(&model);
        Ok(match effort {
            Some(effort) => format!("{name} ({})", Self::reasoning_effort_label(&effort)),
            None => name.to_string(),
        })
    }

    pub(crate) fn refresh_config_model(&mut self) {
        if matches!(
            self.bottom_pane.active_view_id(),
            Some(CONFIG_VIEW_ID | MODEL_CONFIG_VIEW_ID)
        ) {
            self.refresh_config_panel(None);
        }
    }

    #[cfg(test)]
    pub(crate) fn open_current_model_for_test(
        &mut self,
        events: &mut tokio::sync::mpsc::UnboundedReceiver<AppEvent>,
    ) {
        self.handle_key_event(crossterm::event::KeyCode::Enter.into());
        let handoff = std::iter::from_fn(|| events.try_recv().ok())
            .find_map(|event| match event {
                AppEvent::OpenConfigEditor(handoff) => Some(handoff),
                _ => None,
            })
            .expect("open Current model");
        handoff.mark_activation_inactive();
        self.open_config_editor(
            handoff,
            crate::config_panel::ResumeCurrentAvailability::Available,
        );
        self.refresh_config_panel(None);
    }

    // The picker can accept an intermediate choice before asking for effort or scope.
    // Close /model only when dispatch accepts a final selection for this chat.
    pub(crate) fn finish_model_config(&mut self, event: &AppEvent) {
        if matches!(
            event,
            AppEvent::SelectSessionModel { .. }
                | AppEvent::SelectProviderModel { .. }
                | AppEvent::ApplyModelSelection { .. }
                | AppEvent::ApplyAdvancedReasoning { .. }
                | AppEvent::UpdateModel(_)
                | AppEvent::UpdateLunaReserveReasoning { .. }
        ) && self
            .bottom_pane
            .dismiss_active_view_if_id(MODEL_CONFIG_VIEW_ID)
        {
            self.on_modal_or_popup_closed();
        }
    }
}
