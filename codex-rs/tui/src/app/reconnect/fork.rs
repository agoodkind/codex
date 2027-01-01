//! [ag] Fork additions to `reconnect`.

use super::*;
use crate::backend_id::ThreadKey;
use codex_reconnect_policy::Handoff;
use codex_reconnect_policy::OwnerChange;
use codex_reconnect_policy::Recovery;
use codex_reconnect_policy::ResumeError;
use codex_reconnect_policy::Retry;
use codex_reconnect_policy::RetryTarget;

impl ReconnectPresentation {
    pub(super) fn handoff(
        &self,
        target: &AppServerTarget,
        chat: Option<ThreadKey>,
    ) -> Handoff<ThreadKey> {
        let local = chat.filter(|_| matches!(target, AppServerTarget::LocalDaemon { .. }));
        let previous = match self {
            Self::Handoff(key) | Self::Resume(DeferredResume { key, .. }) => Some(*key),
            _ => None,
        };
        Handoff::new(local, previous)
    }
}

pub(super) struct Refusal<'a>(pub(super) &'a color_eyre::Report);

impl ResumeError for Refusal<'_> {
    type Provider = codex_app_server_protocol::ModelProviderError;

    fn blocked_by_update(&self) -> bool {
        thread_open::resume_blocked_by_update(self.0)
    }

    fn active_writer(&self) -> bool {
        crate::app_server_session::is_active_writer_error(self.0)
    }

    fn provider_error(&self) -> Option<Self::Provider> {
        crate::app_server_session::model_provider_error(self.0)
    }
}

/// Fork state while a chat reconnects after a server update.
#[derive(Default)]
pub(in crate::app) struct RecoveryState {
    pub(in crate::app) voice_ended: bool,
    pub(in crate::app) pending_forms: Option<(
        crate::backend_id::ThreadKey,
        Vec<crate::bottom_pane::RestartForm>,
    )>,
    // A timeout changes the notice while the same chat continues to reconnect.
    pub(in crate::app) recovering: Option<crate::backend_id::ThreadKey>,
    pub(in crate::app) retry_now: Arc<tokio::sync::Notify>,
}

// [ag] The daemon refused the first resume before it could apply launch overrides.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) struct DeferredResume {
    pub(in crate::app) key: crate::backend_id::ThreadKey,
    pub(in crate::app) model: ResumeModelSettings,
    pub(in crate::app) permissions: crate::resume_permissions::ResumePermissions,
    pub(in crate::app) provider: Option<String>,
}

#[derive(Debug, thiserror::Error)]
#[error("Codex could not reconnect to the conversation during the update.")]
pub(in crate::app) struct UpdateTimeout(pub(super) crate::backend_id::ThreadKey);

// [ag] A rejected resume can still receive the notification that ends the update.
pub(in crate::app) async fn wait_for_owner(refused: Option<(Box<AppServerSession>, ThreadId)>) {
    let Some((mut session, id)) = refused else {
        return std::future::pending().await;
    };
    let id = id.to_string();
    while let Some(event) = session.next_event().await {
        if let codex_app_server_client::AppServerEvent::ServerNotification(notice) = event.event {
            let change = match notice.as_ref() {
                ServerNotification::DaemonUpdateStatusChanged(status) => OwnerChange::Daemon {
                    updating: status.updating,
                },
                ServerNotification::ThreadServerChanged(status) => OwnerChange::Thread {
                    id: &status.thread_id,
                    updating: status.updating,
                    retiring: status.retiring,
                },
                _ => continue,
            };
            if change.ready_for(&id) {
                return;
            }
        }
    }
    // Respect backoff when a server closes the socket without announcing an owner.
    std::future::pending::<()>().await;
}

impl App {
    pub(super) fn reconnect_retry(&self) -> Retry {
        let target = if matches!(
            self.app_server_target,
            AppServerTarget::LocalDaemon { .. } | AppServerTarget::Remote { .. }
        ) {
            match self.reconnect.presentation {
                ReconnectPresentation::Conversation
                | ReconnectPresentation::Handoff(_)
                | ReconnectPresentation::Resume(_) => Some(RetryTarget::Conversation {
                    has_chat: self.reconnect_thread_id().is_some(),
                }),
                ReconnectPresentation::Overview => Some(RetryTarget::Overview),
                ReconnectPresentation::Background | ReconnectPresentation::Startup(_) => None,
            }
        } else {
            None
        };
        Retry {
            offline: self.reconnect.offline,
            failed: self.reconnect.failed,
            recovering: self.reconnect.fork.recovering.is_some(),
            target,
        }
    }

    pub(super) fn restore_pending_forms(
        &mut self,
        displayed: Option<ThreadKey>,
        provider_restricted: bool,
    ) {
        if let Some((key, forms)) = self.reconnect.fork.pending_forms.take()
            && codex_reconnect_policy::can_restore_forms(
                key,
                displayed,
                self.chat_widget.is_read_only_view(),
                provider_restricted,
            )
        {
            self.chat_widget.restore_reconnect_forms(forms);
        }
    }

    // [ag] Keep launch overrides and input intact across retry windows.
    pub(in crate::app) fn continue_daemon_recovery(&mut self, error: &color_eyre::Report) -> bool {
        let Some(&UpdateTimeout(key)) = error.downcast_ref::<UpdateTimeout>() else {
            return false;
        };
        let selected = self
            .reconnect_thread_id()
            .map(|id| self.selected_backend_id().thread(id));
        match codex_reconnect_policy::after_timeout(
            key,
            selected,
            self.reconnect.fork.recovering,
            matches!(
                self.reconnect.presentation,
                ReconnectPresentation::Resume(_)
            ),
        ) {
            Recovery::Ignore => return false,
            Recovery::Continue => return true,
            Recovery::ShowNotice => {}
            Recovery::BeginHandoff => {
                self.reconnect.presentation = ReconnectPresentation::Handoff(key);
            }
        }
        self.reconnect.fork.recovering = Some(key);
        self.chat_widget.show_daemon_recovery(key.thread_id);
        if let Ok(mut state) = self.agents_overview.view_state.lock() {
            state.connection_notice = Some(self.offline_overview_notice());
        }
        true
    }
}
