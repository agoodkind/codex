//! [ag] Load one released conversation and attach its clients before continuing its turn.

use super::transfer;
use super::transfer::Transfer;
use crate::message_processor::MessageProcessor;
use anyhow::Result;
use anyhow::ensure;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio::sync::OwnedMutexGuard;

#[derive(Serialize, Deserialize)]
pub(super) enum Command {
    BeginMigration,
    Status(ThreadId),
    Load(Box<Transfer>),
    Resume(ThreadId),
    Discard(ThreadId),
}

#[derive(Default)]
enum State {
    #[default]
    Waiting,
    Released,
    Loaded {
        transfer: Box<Transfer>,
        _queue: Option<OwnedMutexGuard<()>>,
        _children: Vec<codex_core::LoadedSuspendedAgent>,
    },
    Running,
}

#[derive(Clone, Default)]
pub(crate) struct Successor(Arc<Mutex<HashMap<ThreadId, Arc<Mutex<State>>>>>);

impl Successor {
    // [ag] Waiting for one writer must not block another chat's recovery.
    async fn state(&self, id: ThreadId) -> OwnedMutexGuard<State> {
        let entry = self.0.lock().await.entry(id).or_default().clone();
        entry.lock_owned().await
    }

    async fn status(&self, id: ThreadId) -> &'static str {
        match &*self.state(id).await {
            State::Waiting => "waiting",
            State::Released => "released",
            State::Loaded { .. } => "loaded",
            State::Running => "running",
        }
    }

    pub(crate) async fn command(&self, processor: &MessageProcessor, request: &str) -> String {
        if request == "transfer:version" {
            return super::version();
        }
        // [ag] Include chats opened directly on the successor after migration began.
        if request == "transfer:owners" {
            let ids = processor
                .thread_processor
                .thread_manager
                .list_thread_ids()
                .await;
            return serde_json::to_string(&ids).expect("Thread IDs serialize as strings");
        }
        match self.apply(processor, request).await {
            Ok(response) => response.to_owned(),
            Err(error) => {
                tracing::warn!("Cannot transfer a conversation: {error:#}");
                "failed".to_owned()
            }
        }
    }

    async fn apply(&self, processor: &MessageProcessor, request: &str) -> Result<&'static str> {
        let command: Command = serde_json::from_str(
            request
                .strip_prefix("transfer:")
                .ok_or_else(|| anyhow::anyhow!("Invalid transfer command"))?,
        )?;
        // Serialize release and commit so a lost reply can never cause two servers to resume.
        match command {
            Command::BeginMigration => Ok("live/v1"),
            Command::Status(id) => Ok(self.status(id).await),
            Command::Load(mut transfer) => {
                let mut state = self.state(transfer.id).await;
                #[cfg(unix)]
                transfer.receive_snapshots()?;
                let id = transfer.id;
                ensure!(
                    matches!(*state, State::Waiting),
                    "Conversation was already transferred"
                );
                let queue = match processor.thread_queue_processor.service.as_ref() {
                    Some(service) => Some(service.dispatch_guard(id).await),
                    None => None,
                };
                let children = transfer::load(processor, &transfer).await?;
                *state = State::Loaded {
                    transfer,
                    _queue: queue,
                    _children: children,
                };
                Ok("loaded")
            }
            Command::Resume(id) => {
                let mut state = self.state(id).await;
                match &*state {
                    State::Running => return Ok("running"),
                    State::Loaded { transfer, .. } => transfer::resume(processor, transfer).await?,
                    State::Waiting | State::Released => {
                        anyhow::bail!("The successor has not loaded the conversation")
                    }
                }
                *state = State::Running;
                drop(state);
                if let Ok(thread) = processor
                    .thread_processor
                    .thread_manager
                    .get_thread(id)
                    .await
                {
                    thread
                        .emit_thread_idle_lifecycle_if_idle(
                            codex_extension_api::ThreadIdleCause::Completed,
                        )
                        .await;
                }
                Ok("running")
            }
            Command::Discard(id) => {
                let mut state = self.state(id).await;
                match &*state {
                    State::Running => return Ok("running"),
                    State::Loaded { .. } => transfer::discard(processor, id).await?,
                    State::Waiting | State::Released => {}
                }
                // Reject a delayed Load after confirming a rollback.
                *state = State::Released;
                Ok("released")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[tokio::test(start_paused = true)]
    async fn ag_live_transfer_reconciles_slow_writers_independently() {
        let successor = Successor::default();
        let first = ThreadId::new();
        let second = ThreadId::new();
        let mut loading = successor.state(first).await;
        let reply = successor.status(first);
        tokio::pin!(reply);
        assert!(futures::poll!(reply.as_mut()).is_pending());
        tokio::time::advance(std::time::Duration::from_secs(21)).await;
        *successor.state(second).await = State::Running;
        assert_eq!(successor.status(second).await, "running");
        *loading = State::Released;
        drop(loading);
        assert_eq!(reply.await, "released");
    }
}
