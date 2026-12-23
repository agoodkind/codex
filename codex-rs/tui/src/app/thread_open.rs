//! Resolve a thread's presentation from the backend's response to an open attempt.
//! Only recognized attachment restrictions allow replaying history without a live composer.

use super::*;
use crate::chatwidget::ReadOnlyThread;
use crate::local_settings::LocalSettings;
use codex_app_server_protocol::ModelProviderError;

#[derive(Debug, thiserror::Error)]
#[error("Failed to load chat history: {0}")]
pub(super) struct HistoryReadError(color_eyre::Report);

enum Restriction {
    ReadOnly(ReadOnlyThread),
    Provider(ModelProviderError),
    // [ag] Retry the original resume when the local server accepts new work.
    Updating(reconnect::DeferredResume),
}

pub(super) fn resume_blocked_by_update(error: &color_eyre::Report) -> bool {
    error
        .downcast_ref::<TypedRequestError>()
        .is_some_and(crate::app_server_session::resume_blocked_by_update)
}

// [ag] A daemon-wide update does not identify the writer of this conversation.
pub(super) fn handoff_in_progress(
    events: &AppEventSender,
    key: crate::backend_id::ThreadKey,
) -> bool {
    events
        .thread_server(key)
        .is_some_and(|server| server.updating || server.retiring)
}

#[derive(Default)]
pub(super) struct ThreadOpenState {
    restriction: Option<Restriction>,
    history_notice: Option<&'static str>,
}

impl ThreadOpenState {
    pub(super) fn read_only(reason: ReadOnlyThread) -> Self {
        Self {
            restriction: Some(Restriction::ReadOnly(reason)),
            history_notice: None,
        }
    }

    pub(super) fn provider(error: ModelProviderError) -> Self {
        Self {
            restriction: Some(Restriction::Provider(error)),
            history_notice: None,
        }
    }

    pub(super) fn is_interactive(&self) -> bool {
        self.restriction.is_none()
    }

    pub(super) fn from_error(
        error: &color_eyre::Report,
        thread_id: ThreadId,
        server: &AppServerSession,
        events: &AppEventSender,
        model: &crate::app_server_session::ResumeModelSettings,
        permissions: crate::resume_permissions::ResumePermissions,
    ) -> Option<Self> {
        let key = server.backend_id().thread(thread_id);
        // [ag] Only a local daemon that announced this handoff can still own the old writer.
        if server.thread_params_mode() == crate::ThreadParamsMode::Embedded
            && !server.uses_embedded_app_server()
            && (resume_blocked_by_update(error)
                || (handoff_in_progress(events, key)
                    && crate::app_server_session::is_active_writer_error(error)))
        {
            Some(Self {
                restriction: Some(Restriction::Updating(reconnect::DeferredResume {
                    key,
                    model: model.clone(),
                    permissions,
                    provider: server.model_provider_override.clone(),
                })),
                history_notice: None,
            })
        } else if let Some(error) = crate::app_server_session::model_provider_error(error) {
            Some(Self::provider(error))
        } else {
            archived_thread::read_only_reason(error, thread_id).map(Self::read_only)
        }
    }

    pub(super) async fn read_history(
        &mut self,
        server: &mut AppServerSession,
        config: &Config,
        local_settings: &LocalSettings,
        thread_id: ThreadId,
    ) -> Result<AppServerStartedThread> {
        let (thread, notice) = server
            .read_thread_for_viewing(config, local_settings, thread_id)
            .await
            .map_err(HistoryReadError)?;
        self.history_notice = notice;
        Ok(thread)
    }

    /// Block startup input before the first history replay.
    pub(super) fn prepare_widget(&self, widget: &mut ChatWidget) {
        match &self.restriction {
            Some(Restriction::Provider(error)) => {
                widget.show_provider_error(error.clone(), /*rejected_message_id*/ None)
            }
            Some(Restriction::ReadOnly(reason)) => widget.show_read_only_thread(*reason),
            Some(Restriction::Updating(resume)) => {
                let sender = widget.event_sender();
                if let Some(mut assignment) = sender.thread_server(resume.key) {
                    assignment.updating = true;
                    sender.set_thread_server(resume.key, assignment);
                } else {
                    sender.set_daemon_updating(resume.key.backend_id, true);
                }
                if let Some(message) = widget.initial_user_message.take() {
                    widget.restore_user_message_to_composer(message);
                }
            }
            None => {}
        }
    }

    pub(super) fn apply(&self, app: &mut App, thread_id: ThreadId) {
        if let Some(Restriction::ReadOnly(reason)) = self.restriction {
            archived_thread::show_read_only_thread(app, thread_id, reason);
        } else if let Some(Restriction::Updating(resume)) = &self.restriction {
            app.ensure_thread_channel(thread_id).mark_replay_only();
            if let Some(mut assignment) = app.app_event_tx.thread_server(resume.key) {
                assignment.updating = true;
                app.update_thread_server(resume.key.backend_id, &assignment);
            } else {
                app.set_daemon_updating(resume.key.backend_id, true);
            }
            app.begin_reconnect();
            app.reconnect.presentation = reconnect::ReconnectPresentation::Resume(resume.clone());
        } else {
            self.prepare_widget(&mut app.chat_widget);
            if matches!(self.restriction, Some(Restriction::Provider(_))) {
                app.cancel_thread_title_generation(thread_id);
                app.threads
                    .fork
                    .suggestions
                    .remove(&app.thread_view_key(thread_id));
            }
            // [ag] Wait for history and draft restoration before opening the picker.
            if app.chat_widget.can_replace_missing_provider()
                && app.chat_widget.no_modal_or_popup_active()
            {
                app.chat_widget.open_model_popup();
            }
        }
        if let Some(notice) = self.history_notice {
            app.chat_widget
                .add_info_message(notice.to_string(), /*hint*/ None);
        }
    }
}
