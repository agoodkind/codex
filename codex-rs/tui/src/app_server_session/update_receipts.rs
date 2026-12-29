//! [ag] Reconcile submissions after a local daemon update.

use super::AppServerSession;
use super::INITIAL_HISTORY_TURN_LIMIT;
use crate::history_cell::InterruptionNotice;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::ThreadQueueListParams;
use codex_app_server_protocol::ThreadQueueListResponse;
use codex_app_server_protocol::ThreadStatus;
use codex_app_server_protocol::Turn;
use codex_app_server_protocol::TurnItemsView;
use codex_app_server_protocol::TurnStatus;
use codex_protocol::ThreadId;
use color_eyre::eyre::Result;
use color_eyre::eyre::ensure;
use std::collections::HashMap;
use std::collections::HashSet;

#[derive(Debug, Default)]
pub(crate) struct LocalUpdateReceipts {
    pub(crate) confirmed: HashSet<String>,
    pub(crate) missing: HashSet<String>,
    pub(crate) continuations: HashMap<String, String>,
    pub(crate) retry_later: bool,
}

// Repeated updates can share a root. The daemon records the exact source ID.
fn active_continuation(latest: &[Turn]) -> Option<(&str, &str)> {
    let [active, interrupted] = latest else {
        return None;
    };
    let source = active
        .client_turn_id
        .as_deref()?
        .strip_prefix("daemon_recovery:")?;
    let root = active.root_turn_id.as_deref()?;
    (active.status == TurnStatus::InProgress
        && !active.id.is_empty()
        && !source.is_empty()
        && !root.is_empty()
        && active.id != source
        && interrupted.id == source
        && interrupted.root_turn_id.as_deref() == Some(root)
        && interrupted.status == TurnStatus::Interrupted
        && InterruptionNotice::is_update(interrupted))
    .then_some((source, active.id.as_str()))
}

impl AppServerSession {
    /// A client ID identifies a receipt. Resubmitting that ID can still execute the prompt twice.
    pub(crate) async fn local_update_receipts(
        &mut self,
        thread_id: ThreadId,
        pending: &[(String, Option<String>)],
    ) -> Result<LocalUpdateReceipts> {
        let mut result = LocalUpdateReceipts::default();
        if pending.is_empty() || self.uses_remote_workspace() || self.uses_embedded_app_server() {
            return Ok(result);
        }
        let wanted: HashSet<_> = pending.iter().map(|(id, _)| id.as_str()).collect();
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
                if wanted.contains(item.client_user_message_id.as_str()) {
                    result.confirmed.insert(item.client_user_message_id);
                }
            }
            if result.confirmed.len() == wanted.len() {
                return Ok(result);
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

        let mut unseen = HashSet::new();
        let mut needs_idle = false;
        for (id, turn) in pending {
            if !result.confirmed.contains(id) {
                if let Some(turn) = turn {
                    unseen.insert(turn.as_str());
                } else {
                    needs_idle = true;
                }
            }
        }
        let status = self
            .thread_read(thread_id, /*include_turns*/ false)
            .await?
            .status;
        let idle = status == ThreadStatus::Idle;
        // Full pages include all item pages for each turn. A viewport, summary or
        // checkpoint cannot establish whether a particular steer was consumed.
        let mut cursor = None;
        let mut seen = HashSet::new();
        let mut ambiguous = HashSet::new();
        let mut running = HashSet::new();
        let mut latest = Vec::new();
        loop {
            let page = self
                .thread_turns_page_with_view(
                    thread_id,
                    cursor,
                    INITIAL_HISTORY_TURN_LIMIT,
                    TurnItemsView::Full,
                )
                .await?;
            for mut turn in page.data {
                ensure!(
                    turn.items_view == TurnItemsView::Full,
                    "Incomplete turn history"
                );
                unseen.remove(turn.id.as_str());
                if turn.status == TurnStatus::InProgress {
                    running.insert(turn.id.clone());
                }
                for item in turn.item_payloads() {
                    if let ThreadItemPayload::UserMessage { client_id, .. } = item {
                        match client_id {
                            Some(id) if wanted.contains(id.as_str()) => {
                                result.confirmed.insert(id.clone());
                            }
                            Some(id) if !id.is_empty() => {}
                            _ => {
                                ambiguous.insert(turn.id.clone());
                            }
                        }
                    }
                }
                if latest.len() < 2 {
                    turn.items = Vec::new();
                    latest.push(turn);
                }
            }
            if result.confirmed.len() == wanted.len() {
                return Ok(result);
            }
            if unseen.is_empty() && (!needs_idle || !idle || !running.is_empty()) {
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

        let continuation = active_continuation(&latest).filter(|(_, active)| {
            matches!(status, ThreadStatus::Active { .. })
                && running.len() == 1
                && !ambiguous.contains(*active)
        });
        for (id, turn) in pending {
            if id.is_empty() || result.confirmed.contains(id) {
                continue;
            }
            if let Some(turn) = turn {
                if ambiguous.contains(turn) {
                    continue;
                }
                if let Some((source, active)) = continuation
                    && turn == source
                {
                    result.continuations.insert(id.clone(), active.to_owned());
                    result.missing.insert(id.clone());
                    continue;
                }
                if unseen.contains(turn.as_str()) {
                    result.retry_later = true;
                    continue;
                }
            } else if !ambiguous.is_empty() {
                continue;
            }
            if idle && running.is_empty() {
                result.missing.insert(id.clone());
            } else {
                result.retry_later = true;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "update_receipts_tests.rs"]
mod tests;
