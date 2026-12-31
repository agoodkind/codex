//! [ag] Fork additions to `reconnect`.

use super::*;
use codex_reconnect_policy::OwnerChange;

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
    // [ag] Keep launch overrides and input intact across retry windows.
    pub(in crate::app) fn continue_daemon_recovery(&mut self, error: &color_eyre::Report) -> bool {
        let Some(&UpdateTimeout(key)) = error.downcast_ref::<UpdateTimeout>() else {
            return false;
        };
        if self.selected_backend_id() != key.backend_id
            || self.reconnect_thread_id() != Some(key.thread_id)
        {
            return false;
        }
        if self.reconnect.fork.recovering != Some(key) {
            self.reconnect.fork.recovering = Some(key);
            if !matches!(
                self.reconnect.presentation,
                ReconnectPresentation::Resume(_)
            ) {
                self.reconnect.presentation = ReconnectPresentation::Handoff(key);
            }
            self.chat_widget.show_daemon_recovery(key.thread_id);
            if let Ok(mut state) = self.agents_overview.view_state.lock() {
                state.connection_notice = Some(self.offline_overview_notice());
            }
        }
        true
    }
}
