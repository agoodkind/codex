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

    /// Remove user messages that the model has not read and return their client IDs.
    ///
    /// `get_pending_input` takes the whole batch under the same lock. Each message is
    /// either withdrawn here or read by the model.
    pub(crate) async fn withdraw_user_input(
        &self,
        active_turn: &Mutex<Option<ActiveTurn>>,
        turn_id: &str,
        client_ids: &[String],
    ) -> Vec<String> {
        let Some(turn_state) = self.turn_state_for_sub_id(active_turn, turn_id).await else {
            return Vec::new();
        };
        let mut turn_state = turn_state.lock().await;
        let pending = &mut turn_state.pending_input;
        let withdrawn = pending
            .items
            .extract_if(.., |entry| {
                matches!(
                    &entry.input,
                    TurnInput::UserInput { client_id: Some(id), metadata, .. }
                        if metadata.origin.is_user() && client_ids.contains(id)
                )
            })
            .filter_map(|entry| match entry.input {
                TurnInput::UserInput { client_id, .. } => client_id,
                _ => None,
            })
            .collect::<Vec<_>>();
        if !withdrawn.is_empty() && !pending.has_user_input() {
            pending.queued_steer = None;
            // A later wait must not resume for a message that is no longer there.
            if pending.items.is_empty() {
                pending.notified_activity = None;
            }
        }
        withdrawn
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
