//! [ag] Handle fork-specific effects without retaining the dispatcher during a side chat start.

use super::App;
use super::AppEvent;
use super::AppRunControl;
use super::AppServerSession;
use super::Result;
use super::tui;
use crate::app_event::SideStartMode;
use crate::chatwidget::UserMessage;
use codex_protocol::ThreadId;
use codex_protocol::openai_models::ModelPreset;
use uuid::Uuid;

/// A reconnect can outlast local settings, rendering or a pending suggestion.
pub(super) fn handles_offline(event: &AppEvent) -> bool {
    matches!(
        event,
        AppEvent::ForkSetting(_)
            | AppEvent::ForkStatusChanged
            | AppEvent::UpdateInlineReasoning(..)
            | AppEvent::ReactToPrompt(_)
            | AppEvent::DismissPromptSuggestion(_)
            | AppEvent::PromptSuggestionStarted { .. }
            | AppEvent::PromptSuggestionFinished { .. }
    )
}

impl App {
    #[cfg(target_os = "macos")]
    pub(super) fn report_keychain_access(&mut self, tui: &tui::Tui, notice: String) {
        if !self.chat_widget.refresh_config_panel(Some(notice.clone())) {
            self.chat_widget.add_info_message(notice, /*hint*/ None);
        }
        tui.frame_requester().schedule_frame();
    }

    /// Building the editor inside the larger dispatcher can exhaust the stack in debug builds.
    pub(super) fn dispatch_start_side<'a>(
        &'a mut self,
        tui: &'a mut tui::Tui,
        server: &'a mut AppServerSession,
        parent: ThreadId,
        message: Option<UserMessage>,
        mode: SideStartMode,
    ) -> futures::future::LocalBoxFuture<'a, Result<AppRunControl>> {
        if self.reconnect.offline || self.chat_widget.has_misalignment_policy_violation() {
            return Box::pin(async { Ok(AppRunControl::Continue) });
        }
        crate::boxed_future!(self.handle_start_side(tui, server, parent, message, mode))
    }

    pub(super) fn refresh_fork_status(&mut self, tui: &mut tui::Tui) {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        crate::fork_update::refresh_result(&tui.frame_requester());
        self.schedule_immediate_resize_reflow(tui);
    }

    pub(super) fn refresh_command_catalog(&mut self, server: &AppServerSession) {
        if server.thread_params_mode() != crate::ThreadParamsMode::Cloud {
            self.chat_widget
                .refresh_mcp_commands(server.request_handle());
        }
    }

    /// A missing provider cannot serve the regular model request.
    pub(super) fn refresh_picker_providers(
        &self,
        server: &AppServerSession,
        request_id: Uuid,
    ) -> bool {
        let replace_missing = self.chat_widget.can_replace_missing_provider();
        if let Some(active) = self.chat_widget.picker_provider(request_id) {
            server.fetch_picker_providers(
                request_id,
                active,
                replace_missing,
                self.chat_widget.event_sender().clone(),
            );
        }
        replace_missing
    }

    pub(super) fn open_picker_reasoning(
        &mut self,
        provider: String,
        model: ModelPreset,
        advanced: bool,
    ) {
        if advanced {
            self.chat_widget
                .open_provider_advanced_reasoning_popup(model, Some(provider));
        } else {
            self.chat_widget
                .open_provider_reasoning_popup(model, Some(provider));
        }
    }
}
