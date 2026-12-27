//! [ag] Keep a pending model selection in the widget that started the conversation.

use super::*;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct StartupPicker {
    enabled: bool,
    pub(super) request: Option<Uuid>,
    pending: Option<(String, String, Option<ReasoningEffortConfig>)>,
}

impl ChatWidget {
    pub(crate) fn enable_startup_picker(&mut self) {
        self.fork.startup_picker.enabled = true;
    }

    pub(super) fn can_pick_startup_model(&self) -> bool {
        self.fork.startup_picker.enabled
            && self.thread_id.is_none()
            && self.model_catalog.provider().is_some()
            && !self.blocks_direct_input
            && !self.is_read_only_view()
            && !self.read_only_history
            && !self.thread_stream_disconnected
    }

    pub(super) fn startup_picker_open(&self) -> bool {
        self.fork.startup_picker.request.is_some()
    }

    pub(crate) fn accept_picker_scope(
        &mut self,
        thread_id: Option<ThreadId>,
        startup_picker: Option<Uuid>,
    ) -> bool {
        if let Some(request) = startup_picker {
            if self.fork.startup_picker.request != Some(request) {
                return false;
            }
        } else if self.thread_id != thread_id {
            return false;
        }
        if self.model_catalog.provider_may_have_changed() {
            if startup_picker.is_some() {
                self.reject_startup_model();
                self.dismiss_stale_model_picker();
            }
            return false;
        }
        true
    }

    pub(crate) fn stage_startup_selection(&mut self, event: &AppEvent) -> bool {
        let (provider, model, effort) = match event {
            AppEvent::SelectProviderModel {
                provider,
                model,
                effort,
            } => (provider.as_str(), model, effort),
            AppEvent::SelectSessionModel {
                model,
                effort,
                service_tier: None,
            } => {
                let Some(provider) = self.model_catalog.provider() else {
                    return false;
                };
                (provider, model, effort)
            }
            _ => return false,
        };
        self.fork.startup_picker.pending =
            Some((provider.to_owned(), model.clone(), effort.clone()));
        true
    }

    pub(crate) fn take_startup_model(
        &mut self,
    ) -> Option<(String, String, Option<ReasoningEffortConfig>)> {
        self.fork.startup_picker.pending.take()
    }

    pub(crate) fn reject_startup_model(&mut self) {
        self.fork.startup_picker.pending = None;
        self.reject_startup_mode();
        self.add_error_message(
            "Codex could not apply the startup model. Check /model before sending the prompt."
                .into(),
        );
    }

    pub(crate) fn settle_startup_picker(&mut self) {
        if self.fork.startup_picker.request.take().is_some() && self.is_session_configured() {
            self.submit_initial_user_message_if_pending();
        }
    }

    pub(super) fn attach_startup_picker(&mut self, provider: &str) -> bool {
        if !std::mem::take(&mut self.fork.startup_picker.enabled)
            || self.model_catalog.provider() != Some(provider)
        {
            if self.fork.startup_picker.pending.is_some() {
                self.reject_startup_model();
            }
            self.fork.startup_picker.request = None;
            return false;
        }
        self.startup_picker_open()
    }
}
