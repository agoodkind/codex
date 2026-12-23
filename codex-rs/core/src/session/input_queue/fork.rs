//! [ag] Fork additions to `input_queue`.

use super::*;
use crate::agent::control::LocalAgentRuntime;

impl PendingMailboxCommunication {
    pub(in crate::session) fn can_save_for_update(&self) -> bool {
        self.communication.awaits_result_write()
            && !self.communication.trigger_turn
            && self.injected_after.is_empty()
    }
}

impl InputQueue {
    // [ag] Temporary chats cannot append unread results to a writer on shutdown.
    pub(in crate::session) fn temporary_results_for_update(
        &self,
    ) -> Option<Vec<crate::PendingAgentMessage>> {
        let mut pending = self.mailbox_pending_mails.try_lock().ok()?;
        self.read_mailbox(&mut pending);
        pending
            .iter()
            .map(|mail| {
                mail.can_save_for_update()
                    .then(|| mail.communication.clone())
            })
            .collect()
    }

    // [ag] Defer instead of waiting for a delivery while the tree excludes new starts.
    pub(in crate::session) fn queued_results_for_update(&self) -> Option<usize> {
        let mut pending = self.mailbox_pending_mails.try_lock().ok()?;
        self.read_mailbox(&mut pending);
        pending
            .iter()
            .all(PendingMailboxCommunication::can_save_for_update)
            .then_some(pending.len())
    }

    pub(in crate::session) async fn close_root_for_update(
        &self,
        runtime: &LocalAgentRuntime,
        save_results: bool,
    ) -> Result<(), IdleUpdateBlocker> {
        let mut pending = self.mailbox_pending_mails.lock().await;
        runtime.close_for_update(save_results, || {
            self.read_mailbox(&mut pending);
            pending
                .iter()
                .all(|mail| save_results && mail.can_save_for_update())
                .then_some(pending.len())
        })
    }
}

impl TurnInput {
    /// Only this submission supplies the hook context.
    pub(crate) fn client_context(&self) -> Option<std::collections::HashMap<String, String>> {
        match self {
            TurnInput::UserInput { metadata, .. } => metadata.client_context.clone(),
            _ => None,
        }
    }
}
