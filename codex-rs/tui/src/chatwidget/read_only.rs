//! Frozen transcript views preserve drafts while their live attachment is unavailable.

use super::*;
use codex_app_server_protocol::ModelProviderError;

/// The blocked transcript notice currently replacing the composer.
#[derive(Clone, Copy)]
pub(super) enum BlockedThreadView<'a> {
    ProviderError(&'a ModelProviderError),
    ReadOnly(ReadOnlyThread),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadOnlyThread {
    ExternalWriter,
    // [ag] Use the read-only controls while the server changes.
    Updating,
    Archived,
    Unarchived,
}

impl ReadOnlyThread {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Updating => "Codex will reconnect automatically. Press R to retry now.",
            Self::ExternalWriter => "Close it there and press R to continue here.",
            Self::Unarchived => "Check the conversation’s status before trying to resume it again.",
            Self::Archived => "Press U to unarchive this thread and continue here.",
        }
    }

    pub(super) fn action(self) -> (&'static str, &'static str) {
        match self {
            Self::ExternalWriter | Self::Updating | Self::Unarchived => ("r", "retry"),
            Self::Archived => ("u", "unarchive"),
        }
    }
}

impl ChatWidget {
    pub(crate) const DAEMON_UPDATE_NOTICE: &'static str = "Updating Codex";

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
    pub(super) fn handoff_turn_id(&self) -> Option<&str> {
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
        self.daemon_updating()
            // [ag] Offline input uses the draft-only composer until the owner replies.
            && !self.statusline_disconnected
            && !self.bottom_pane.has_active_view()
            && !self
                .bottom_pane
                .questions
                .as_ref()
                .is_some_and(|q| q.expanded)
    }

    // [ag] The update only changes the controls. Keep approvals and live output active.
    pub(crate) fn locked_thread(&self) -> Option<ReadOnlyThread> {
        match self.read_only_thread {
            Some(ReadOnlyThread::ExternalWriter)
                if self.thread_server().is_some_and(|server| server.updating) =>
            {
                Some(ReadOnlyThread::Updating)
            }
            Some(reason) => Some(reason),
            None => self
                .update_blocks_composer()
                .then_some(ReadOnlyThread::Updating),
        }
    }

    pub(super) fn blocked_thread_view(&self) -> Option<BlockedThreadView<'_>> {
        self.provider_error
            .as_ref()
            .map(BlockedThreadView::ProviderError)
            .or_else(|| self.locked_thread().map(BlockedThreadView::ReadOnly))
    }

    pub(super) fn blocked_thread_command_center_key(&self) -> Option<crate::key_hint::KeyBinding> {
        self.bottom_pane
            .agents_navigation_hint_for(|key| self.blocked_thread_command_center_key_pressed(key))
    }

    pub(crate) fn blocked_thread_command_center_key_pressed(&self, key: KeyEvent) -> bool {
        let Some(view) = self.blocked_thread_view() else {
            return false;
        };
        // Fixed recovery and exit actions run before configurable navigation.
        let reserved = match view {
            BlockedThreadView::ProviderError(_) => {
                key.modifiers.is_empty()
                    && (matches!(key.code, KeyCode::Esc | KeyCode::Char('n'))
                        || (key.code == KeyCode::Char('m') && self.can_replace_missing_provider())
                        || (key.code == KeyCode::Char('c') && self.rollout_path().is_some()))
            }
            BlockedThreadView::ReadOnly(reason) => match key.code {
                KeyCode::Char('c' | 'C') => {
                    key.modifiers.difference(KeyModifiers::SHIFT) == KeyModifiers::CONTROL
                }
                KeyCode::Char(ch) if KeyModifiers::SHIFT.contains(key.modifiers) => {
                    match ch.to_ascii_lowercase() {
                        'q' => true,
                        'f' => reason == ReadOnlyThread::ExternalWriter,
                        'u' => reason == ReadOnlyThread::Archived,
                        'r' => reason != ReadOnlyThread::Archived,
                        _ => false,
                    }
                }
                KeyCode::Esc => key.modifiers.is_empty(),
                _ => false,
            },
        };
        key.kind == KeyEventKind::Press && !reserved && self.agents_navigation_key_available(key)
    }

    #[cfg(test)]
    pub(crate) fn show_external_writer_thread(&mut self) {
        self.show_read_only_thread(ReadOnlyThread::ExternalWriter);
    }

    pub(crate) fn show_read_only_thread(&mut self, reason: ReadOnlyThread) {
        self.cancel_image_submission();
        self.blocks_direct_input = true;
        self.read_only_thread = Some(reason);
        self.input_queue.suppress_queue_autosend = true;
        self.set_initial_user_message_submit_suppressed(/*suppressed*/ true);
        if let Some(message) = self.initial_user_message.take() {
            self.restore_user_message_to_composer(message);
        }
        self.pause_unavailable_thread();
        if let Some(questions) = &mut self.bottom_pane.questions {
            questions.set_expanded(/*expanded*/ false);
        }
        if let Some(cell) = self.transcript.active_cell.as_mut() {
            if let Some(exec) = cell.as_any_mut().downcast_mut::<ExecCell>() {
                exec.freeze_snapshot();
            } else if let Some(tool) = cell.as_any_mut().downcast_mut::<McpToolCallCell>() {
                tool.freeze_snapshot();
            }
        }
        self.bottom_pane
            .set_composer_input_enabled(/*enabled*/ false, /*placeholder*/ None);
        self.request_redraw();
    }

    pub(crate) fn is_external_writer_view(&self) -> bool {
        self.read_only_thread == Some(ReadOnlyThread::ExternalWriter)
    }

    pub(crate) fn is_archived_view(&self) -> bool {
        self.read_only_thread == Some(ReadOnlyThread::Archived)
    }

    pub(crate) fn is_read_only_view(&self) -> bool {
        self.read_only_thread.is_some()
    }
}
