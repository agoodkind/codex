//! [ag] Reconcile submissions after a local daemon update.

use super::AppServerSession;
use super::INITIAL_HISTORY_TURN_LIMIT;
use crate::history_cell::InterruptionNotice;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::ThreadQueueListParams;
use codex_app_server_protocol::ThreadQueueListResponse;
use codex_app_server_protocol::ThreadStatus;
use codex_app_server_protocol::TurnItemsView;
use codex_app_server_protocol::TurnStatus;
use codex_protocol::ThreadId;
pub(crate) use codex_update_receipts::LocalUpdateReceipts;
use codex_update_receipts::Queue;
use codex_update_receipts::ThreadState;
use codex_update_receipts::Turn;
use codex_update_receipts::TurnState;
use color_eyre::eyre::Result;
use color_eyre::eyre::ensure;
use std::collections::HashSet;

impl AppServerSession {
    /// A client ID identifies a receipt. Resubmitting that ID can still execute the prompt twice.
    pub(crate) async fn local_update_receipts(
        &mut self,
        thread_id: ThreadId,
        pending: &[(String, Option<String>)],
    ) -> Result<LocalUpdateReceipts> {
        if pending.is_empty() || self.uses_remote_workspace() || self.uses_embedded_app_server() {
            return Ok(LocalUpdateReceipts::default());
        }
        let mut queue = Queue::new(pending);
        // A queued submission disappears from the server queue when its turn starts.
        // Check the queue first so a newly started turn can still confirm receipt.
        let mut cursor = None;
        let mut seen = HashSet::new();
        loop {
            let request_id = self.next_request_id();
            let page: ThreadQueueListResponse = self
                .request_handle
                .request_typed(ClientRequest::ThreadQueueList {
                    request_id,
                    params: ThreadQueueListParams {
                        thread_id: thread_id.to_string(),
                        cursor,
                        limit: Some(100),
                    },
                })
                .await?;
            for item in page.data {
                queue.record(item.client_user_message_id);
            }
            if queue.all_confirmed() {
                return Ok(queue.into_receipts());
            }
            let Some(next) = page.next_cursor else {
                break;
            };
            ensure!(
                !next.is_empty() && seen.insert(next.clone()),
                "Incomplete queue page"
            );
            cursor = Some(next);
        }

        let status = self
            .thread_read(thread_id, /*include_turns*/ false)
            .await?
            .status;
        let mut history = queue.history(match status {
            ThreadStatus::Idle => ThreadState::Idle,
            ThreadStatus::Active { .. } => ThreadState::Active,
            _ => ThreadState::Other,
        });
        // Full pages include all item pages for each turn. A viewport, summary or
        // checkpoint cannot establish whether a particular steer was consumed.
        let mut cursor = None;
        let mut seen = HashSet::new();
        loop {
            let page = self
                .thread_turns_page_with_view(
                    thread_id,
                    cursor,
                    INITIAL_HISTORY_TURN_LIMIT,
                    TurnItemsView::Full,
                )
                .await?;
            for turn in page.data {
                ensure!(
                    turn.items_view == TurnItemsView::Full,
                    "Incomplete turn history"
                );
                let state = match turn.status {
                    TurnStatus::InProgress => TurnState::Running,
                    TurnStatus::Interrupted if InterruptionNotice::is_update(&turn) => {
                        TurnState::InterruptedByUpdate
                    }
                    _ => TurnState::Other,
                };
                let messages = turn
                    .items
                    .into_iter()
                    .filter_map(|item| match item.payload {
                        ThreadItemPayload::UserMessage { client_id, .. } => Some(client_id),
                        _ => None,
                    });
                history.record(
                    Turn {
                        id: turn.id,
                        root_turn_id: turn.root_turn_id,
                        client_turn_id: turn.client_turn_id,
                        state,
                    },
                    messages,
                );
            }
            if !history.needs_more() {
                break;
            }
            let Some(next) = page.next_cursor else {
                break;
            };
            ensure!(
                !next.is_empty() && seen.insert(next.clone()),
                "Incomplete history page"
            );
            cursor = Some(next);
        }

        Ok(history.finish())
    }
}

#[cfg(test)]
#[path = "update_receipts_tests.rs"]
mod tests;
