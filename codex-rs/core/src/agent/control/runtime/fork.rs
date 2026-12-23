//! [ag] Fork additions to `runtime`.

use super::*;
use crate::IdleUpdateBlocker;

impl LocalAgentRuntime {
    // [ag] A sibling waiting for a message must not freeze the agent that can reply.
    pub(crate) fn begin_agent_wait(&self) -> impl Drop + use<> {
        struct Waiting(tokio::sync::watch::Sender<usize>);

        impl Drop for Waiting {
            fn drop(&mut self) {
                self.0.send_modify(|count| *count -= 1);
            }
        }

        self.shutdown_state
            .waiting_agents
            .send_modify(|count| *count += 1);
        Waiting(self.shutdown_state.waiting_agents.clone())
    }

    pub(crate) fn watch_agent_waits(&self) -> tokio::sync::watch::Receiver<usize> {
        self.shutdown_state.waiting_agents.subscribe()
    }

    // [ag] A successful flush cannot recover a write that the writer rejected.
    pub(crate) fn mark_incomplete_history(&self) {
        self.shutdown_state
            .incomplete_history
            .store(true, Ordering::Release);
    }

    // [ag] An unfinished turn cannot transfer unread results.
    pub(crate) fn close_for_root_update(&self) -> bool {
        self.close_for_update(/*save_results*/ false, || Some(0))
            .is_ok()
    }

    // [ag] Inspect the mailbox after excluding new children. A child still
    // publishing a result retains its membership until delivery finishes.
    pub(crate) fn close_for_update(
        &self,
        save_results: bool,
        queued_results: impl FnOnce() -> Option<usize>,
    ) -> Result<(), IdleUpdateBlocker> {
        self.close_tree_for_update(/*members*/ 1, &[], save_results, queued_results)
    }

    // [ag] A live transfer accounts for each loaded session, including idle children.
    // Extra memberships indicate startup, publication or teardown still in progress.
    pub(crate) fn close_tree_for_update(
        &self,
        members: usize,
        waiting_children: &[ThreadId],
        save_results: bool,
        queued_results: impl FnOnce() -> Option<usize>,
    ) -> Result<(), IdleUpdateBlocker> {
        let state = &self.shutdown_state;
        let watchers = state
            .admission
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.disposition.get().is_some() || state.members.is_closed() {
            return Err(IdleUpdateBlocker::ShuttingDown);
        }
        let passive = watchers
            .iter()
            .filter(|(id, _)| waiting_children.contains(id))
            .map(|(_, count)| *count)
            .sum::<usize>();
        if state.members.len() != members + passive {
            return Err(IdleUpdateBlocker::ActiveChild);
        }
        if state.incomplete_history.load(Ordering::Acquire) {
            return Err(IdleUpdateBlocker::IncompleteHistory);
        }
        let mut receipts = queued_results().ok_or(IdleUpdateBlocker::PendingMail)?;
        let pending = self
            .mailboxes
            .pending_results_for_update()
            .ok_or(IdleUpdateBlocker::PendingMail)?;
        if !pending.is_empty() {
            if !save_results {
                return Err(IdleUpdateBlocker::PendingMail);
            }
            // Only save_results_after_eviction can reopen these parent writers.
            let agents = self.registry.live_agents();
            for (parent, count) in pending {
                if !agents.iter().any(|agent| agent.agent_id == Some(parent))
                    || self.registry.evicted_environments(parent).is_none()
                {
                    return Err(IdleUpdateBlocker::PendingMail);
                }
                receipts += count;
            }
        }
        if self.unconfirmed_results.load(Ordering::Acquire) != receipts {
            return Err(IdleUpdateBlocker::OutstandingWrites);
        }
        if !state.members.close() {
            return Err(IdleUpdateBlocker::ShuttingDown);
        }
        Ok(())
    }
}
