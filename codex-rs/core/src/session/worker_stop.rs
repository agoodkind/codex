//! [ag] Acknowledge an interrupt after the worker releases its slot.

use super::Session;
use super::SessionIo;
use super::Submission;
use super::SubmissionOp;
use super::new_submission_id;
use crate::agent::host::AgentRuntimeServices;
use codex_protocol::SessionId;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SessionSource;
use codex_protocol::protocol::SubAgentSource;
use std::sync::Arc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tokio_util::sync::DropGuard;

/// Task registration and interruption snapshot these under the active-turn lock.
/// A task taken out of the active turn for abort can still hold its slot.
#[derive(Default)]
pub(crate) struct WorkerSlots(Vec<CancellationToken>);

#[cfg(test)]
struct WorkerStopReceived;

#[cfg(test)]
impl Session {
    pub(super) fn record_worker_stop(&self) {
        self.services
            .thread_extension_data
            .insert(WorkerStopReceived);
    }

    pub(crate) fn received_worker_stop(&self) -> bool {
        self.services
            .thread_extension_data
            .get::<WorkerStopReceived>()
            .is_some()
    }
}

impl SessionIo {
    pub(crate) async fn stop_worker(&self) -> CodexResult<()> {
        let (tx, rx) = oneshot::channel();
        self.submit_with_id(Box::new(Submission {
            id: new_submission_id(),
            op: SubmissionOp::StopWorker(tx),
            trace: None,
            turn_extension_init: None,
            parent_turn_id: None,
            root_turn_id: None,
            residency_guard: None,
            message_delivery: None,
        }))
        .await?;
        // A stop queued behind shutdown can keep its reply sender alive after the loop exits.
        let slots = tokio::select! {
            biased;
            slots = rx => slots.map_err(|_| CodexErr::InternalAgentDied)?,
            () = self.session_loop_termination.clone() => return Err(CodexErr::InternalAgentDied),
        };
        for slot in &slots.0 {
            slot.cancelled().await;
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn is_hosted_worker(&self) -> bool {
        matches!(self.agent_runtime, AgentRuntimeServices::Host(_))
            && self.session_id() != SessionId::from(self.thread_id)
    }

    pub(crate) fn ensure_stoppable_worker(&self, source: &SessionSource) -> CodexResult<()> {
        if self
            .multi_agent_version()
            .is_some_and(MultiAgentVersion::uses_v2_runtime)
            && (matches!(
                source,
                SessionSource::SubAgent(SubAgentSource::ThreadSpawn { .. })
            ) || self.is_hosted_worker())
        {
            Ok(())
        } else {
            Err(CodexErr::UnsupportedOperation(
                "Only V2 and V3 workers support this interruption.".into(),
            ))
        }
    }

    pub(crate) fn track_worker_slot(&self) -> Option<DropGuard> {
        if !self
            .multi_agent_version()
            .is_some_and(MultiAgentVersion::uses_v2_runtime)
        {
            return None;
        }
        let mut slots = self.worker_slots().0.clone();
        slots.retain(|slot| !slot.is_cancelled());
        let released = CancellationToken::new();
        slots.push(released.clone());
        self.services
            .thread_extension_data
            .insert(WorkerSlots(slots));
        Some(released.drop_guard())
    }

    pub(super) fn worker_slots(&self) -> Arc<WorkerSlots> {
        self.services
            .thread_extension_data
            .get_or_init(WorkerSlots::default)
    }
}
