//! [ag] Fork additions to `input_queue`.

use super::*;
use crate::IdleUpdateBlocker;
use crate::agent::control::LocalAgentRuntime;
use codex_suspension_policy::PendingMail;
use codex_suspension_policy::saved_result_count;
use codex_update_receipts::AfterWithdrawal;
use codex_update_receipts::Withdrawal;

impl PendingMailboxCommunication {
    fn pending_mail(&self) -> PendingMail {
        PendingMail {
            awaits_result_write: self.communication.awaits_result_write(),
            trigger_turn: self.communication.trigger_turn,
            has_injected_input: !self.injected_after.is_empty(),
        }
    }
}

impl InputQueue {
    fn result_count_for_update(
        &self,
        pending: &mut VecDeque<PendingMailboxCommunication>,
        save_results: bool,
    ) -> Option<usize> {
        self.read_mailbox(pending);
        saved_result_count(
            pending
                .iter()
                .map(PendingMailboxCommunication::pending_mail),
            save_results,
        )
    }

    pub(crate) fn can_evict_for_update(&self) -> bool {
        let mut pending = self.lock_mailbox();
        self.result_count_for_update(&mut pending, /*save_results*/ true)
            .is_some()
    }

    // [ag] Temporary chats cannot append unread results to a writer on shutdown.
    pub(in crate::session) fn temporary_results_for_update(
        &self,
    ) -> Option<Vec<crate::PendingAgentMessage>> {
        let mut pending = self.mailbox_pending_mails.try_lock().ok()?;
        self.read_mailbox(&mut pending);
        pending
            .iter()
            .map(|mail| {
                mail.pending_mail()
                    .can_save()
                    .then(|| mail.communication.clone())
            })
            .collect()
    }

    // [ag] Defer instead of waiting for a delivery while the tree excludes new starts.
    pub(in crate::session) fn queued_results_for_update(&self) -> Option<usize> {
        let mut pending = self.mailbox_pending_mails.try_lock().ok()?;
        self.result_count_for_update(&mut pending, /*save_results*/ true)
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
        let mut active = active_turn.lock().await;
        let Some(running) = active.as_mut().and_then(ActiveTurn::running_mut) else {
            return Vec::new();
        };
        let Some(request) = Withdrawal::for_turn(&running.turn_context.sub_id, turn_id, client_ids)
        else {
            return Vec::new();
        };
        let pending = &mut running.pending_input;
        let withdrawn = pending
            .items
            .extract_if(.., |entry| {
                matches!(
                    &entry.input,
                    TurnInput::UserInput { client_id: Some(id), metadata, .. }
                        if request.matches(metadata.origin.is_user(), id)
                )
            })
            .filter_map(|entry| match entry.input {
                TurnInput::UserInput { client_id, .. } => client_id,
                _ => None,
            })
            .collect::<Vec<_>>();
        let cleanup = codex_update_receipts::after_withdrawal(
            !withdrawn.is_empty(),
            || pending.has_user_input(),
            pending.items.is_empty(),
        );
        if cleanup != AfterWithdrawal::Keep {
            pending.queued_steer = None;
            // A later wait must not resume for a message that is no longer there.
            if cleanup == AfterWithdrawal::ClearSteerAndActivity {
                pending.notified_activity = None;
            }
        }
        withdrawn
    }

    pub(in crate::session) fn close_root_for_update(
        &self,
        runtime: &LocalAgentRuntime,
        save_results: bool,
    ) -> Result<(), IdleUpdateBlocker> {
        let mut pending = self.lock_mailbox();
        runtime.close_for_update(save_results, || {
            self.result_count_for_update(&mut pending, save_results)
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
