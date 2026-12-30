use super::ChatWidget;
#[cfg(test)]
use crate::app_event::AppEvent;
use crate::config_panel::CONFIG_VIEW_ID;

impl ChatWidget {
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
        if self.bottom_pane.active_view_id() == Some(CONFIG_VIEW_ID) {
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
}
