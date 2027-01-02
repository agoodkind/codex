//! [ag] Fork additions to `read_only`.

use super::*;

impl ChatWidget {
    // [ag] The same client can display conversations on different server versions.
    pub(crate) fn thread_server(
        &self,
    ) -> Option<codex_app_server_protocol::ThreadServerChangedNotification> {
        let owner = self.view_id().backend_id?;
        self.app_event_tx
            .thread_server(owner.thread(self.thread_id()?))
    }

    pub(crate) fn server_retiring(&self) -> bool {
        self.thread_server().is_some_and(|server| server.retiring)
    }

    // [ag] A completed turn may still appear in the transcript.
    pub(in crate::chatwidget) fn handoff_turn_id(&self) -> Option<&str> {
        if self.is_agent_turn_running() {
            self.last_turn_id()
        } else {
            self.admitted_turn_id()
        }
    }

    pub(crate) fn daemon_updating(&self) -> bool {
        self.view_id()
            .backend_id
            .is_some_and(|owner| self.app_event_tx.daemon_updating(owner))
            || self.thread_server().is_some_and(|server| server.updating)
    }

    pub(crate) fn update_blocks_composer(&self) -> bool {
        codex_pane_policy::input::update_blocks_composer(
            self.daemon_updating()
                || self.update_timeout.is_some()
                || (self.statusline_disconnected && self.server_retiring()),
            self.bottom_pane.has_active_view(),
            self.bottom_pane
                .questions
                .as_ref()
                .is_some_and(|q| q.expanded),
        )
    }

    // [ag] The update only changes the controls. Keep approvals and live output active.
    pub(crate) fn locked_thread(&self) -> Option<ReadOnlyThread> {
        lock_reason(
            self.read_only_thread,
            || self.thread_server().is_some_and(|server| server.updating),
            || self.update_blocks_composer(),
        )
    }
}

// A daemon update cannot hide an independent writer on another server.
fn lock_reason(
    current: Option<ReadOnlyThread>,
    writer_updating: impl FnOnce() -> bool,
    update_blocks_composer: impl FnOnce() -> bool,
) -> Option<ReadOnlyThread> {
    match current {
        Some(ReadOnlyThread::ExternalWriter) if writer_updating() => Some(ReadOnlyThread::Updating),
        Some(reason) => Some(reason),
        None => update_blocks_composer().then_some(ReadOnlyThread::Updating),
    }
}
