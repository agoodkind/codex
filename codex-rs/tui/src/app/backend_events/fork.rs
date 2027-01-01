//! [ag] Applies server updates and suggestion events to the chats that they affect.

use crate::app::App;
use crate::backend_id::BackendId;
use codex_app_server_protocol::ServerNotification;
use codex_protocol::ThreadId;

impl App {
    /// Handle an event from a server that does not run the displayed chat.
    pub(super) fn handle_parked_fork_event(
        &mut self,
        owner: BackendId,
        notification: &ServerNotification,
    ) -> bool {
        if self.selected_backend_id() == owner {
            return false;
        }
        if let ServerNotification::DaemonUpdateStatusChanged(status) = notification {
            self.set_daemon_updating(owner, status.updating);
            return true;
        }
        self.handle_thread_server_event(owner, notification)
            || self.route_prompt_notification(owner, notification)
    }

    pub(super) fn forget_server_updates(&mut self, owner: BackendId) {
        if self.selected_backend_id() != owner {
            self.app_event_tx.clear_thread_servers(owner);
            self.app_event_tx.set_daemon_updating(owner, false);
        }
    }

    // [ag] Apply the notice to every view on this server, including views opened during the update.
    pub(in crate::app) fn set_daemon_updating(&mut self, owner: BackendId, updating: bool) {
        if !self.app_event_tx.set_daemon_updating(owner, updating) {
            return;
        }
        if self.selected_backend_id() == owner {
            self.app_event_tx
                .send(crate::app_event::AppEvent::ForkStatusChanged);
        }
        if codex_reconnect_policy::can_drain_after_update(
            updating,
            self.reconnect.offline,
            self.selected_backend_id() == owner,
        ) {
            self.chat_widget.maybe_send_next_queued_input();
        }
        self.chat_widget.request_redraw();
    }

    // [ag] Ignore a close that the old process queued before it released this chat.
    pub(in crate::app) fn handle_thread_server_event(
        &mut self,
        owner: BackendId,
        notification: &ServerNotification,
    ) -> bool {
        match notification {
            ServerNotification::ThreadServerChanged(status) => {
                self.update_thread_server(owner, status);
                true
            }
            ServerNotification::ThreadClosed(closed) => ThreadId::from_string(&closed.thread_id)
                .ok()
                .and_then(|id| self.app_event_tx.thread_server(owner.thread(id)))
                .is_some_and(|status| {
                    codex_reconnect_policy::ignore_close_during_update(
                        status.retiring,
                        status.updating,
                    )
                }),
            _ => false,
        }
    }

    // [ag] Do not block other conversations when a server releases one thread.
    pub(in crate::app) fn update_thread_server(
        &mut self,
        owner: BackendId,
        server: &codex_app_server_protocol::ThreadServerChangedNotification,
    ) {
        let Ok(id) = ThreadId::from_string(&server.thread_id) else {
            tracing::warn!("Ignoring an invalid thread ID in a daemon update notice");
            return;
        };
        let previous = self.app_event_tx.thread_server(owner.thread(id));
        let changed = previous.is_some_and(|old| old.updating || old.retiring)
            != (server.updating || server.retiring);
        self.app_event_tx
            .set_thread_server(owner.thread(id), server.clone());
        if self.selected_backend_id() == owner && self.chat_widget.thread_id() == Some(id) {
            if changed {
                self.app_event_tx
                    .send(crate::app_event::AppEvent::ForkStatusChanged);
            }
            if !server.updating && !self.reconnect.offline {
                self.chat_widget.maybe_send_next_queued_input();
            }
            self.chat_widget.request_redraw();
        }
    }
}
