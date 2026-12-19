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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Epoch {
    pub source: u32,
    pub target: u32,
    pub generation: u64,
}

#[derive(Default)]
struct Slot {
    epoch: Option<Epoch>,
    state: State,
}

impl Slot {
    fn accept(&mut self, epoch: Option<Epoch>) -> Result<()> {
        if let Some(next) = epoch {
            ensure!(next.target == std::process::id(), "Wrong handoff recipient");
        }
        if self.epoch == epoch {
            return Ok(());
        }
        ensure!(
            matches!(self.state, State::Waiting | State::Released),
            "The current owner has not released this chat"
        );
        if let Some(previous) = self.epoch {
            ensure!(
                epoch
                    .is_some_and(|next| next.source == previous.source
                        && next.generation > previous.generation),
                "Stale handoff generation"
            );
        }
        self.state = State::Waiting;
        self.epoch = epoch;
        Ok(())
    }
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
pub(crate) struct Successor(Arc<Mutex<HashMap<ThreadId, Arc<Mutex<Slot>>>>>);

impl Successor {
    #[cfg(unix)]
    pub(super) async fn committed(&self) -> std::collections::HashSet<String> {
        let entries = self.0.lock().await.clone();
        let mut ids = std::collections::HashSet::new();
        for (id, entry) in entries {
            if matches!(
                entry.lock().await.state,
                State::Loaded { .. } | State::Running
            ) {
                ids.insert(id.to_string());
            }
        }
        ids
    }

    // A later failed update may return the same chat from a different process.
    pub(super) async fn finish_return(&self) {
        self.0.lock().await.clear();
    }

    // [ag] The updater verifies predecessor exit before requesting promotion.
    // A source crash can leave a fully loaded tree waiting for Resume.
    pub(crate) async fn resume_loaded(&self, processor: &MessageProcessor) -> Result<()> {
        let entries = self.0.lock().await.clone();
        for (id, entry) in entries {
            let slot = entry.lock().await;
            if !matches!(slot.state, State::Loaded { .. }) {
                continue;
            }
            let operation = Command::Resume(id);
            let request = if let Some(epoch) = slot.epoch {
                format!(
                    "transfer:v2:{}",
                    serde_json::to_string(&(epoch, operation))?
                )
            } else {
                format!("transfer:{}", serde_json::to_string(&operation)?)
            };
            drop(slot);
            ensure!(
                self.apply(processor, &request).await? == "running",
                "Could not resume the loaded conversation"
            );
        }
        Ok(())
    }

    // [ag] Waiting for one writer must not block another chat's recovery.
    async fn state(&self, id: ThreadId) -> OwnedMutexGuard<Slot> {
        let entry = self.0.lock().await.entry(id).or_default().clone();
        entry.lock_owned().await
    }

    fn status(state: &State) -> &'static str {
        match state {
            State::Waiting => "waiting",
            State::Released => "released",
            State::Loaded { .. } => "loaded",
            State::Running => "running",
        }
    }

    pub(crate) async fn command(&self, processor: &MessageProcessor, request: &str) -> String {
        if request == "transfer:version" {
            return codex_build_info::runtime_version().to_owned();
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
        let payload = request
            .strip_prefix("transfer:")
            .ok_or_else(|| anyhow::anyhow!("Invalid transfer command"))?;
        let (epoch, command) = if let Some(payload) = payload.strip_prefix("v2:") {
            let (epoch, command): (Epoch, Command) = serde_json::from_str(payload)?;
            (Some(epoch), command)
        } else {
            (None, serde_json::from_str(payload)?)
        };
        let id = match &command {
            Command::BeginMigration => return Ok("live/v1"),
            Command::Load(transfer) => transfer.id,
            Command::Resume(id) | Command::Discard(id) | Command::Status(id) => *id,
        };
        let mut slot = self.state(id).await;
        slot.accept(epoch)?;
        let state = &mut slot.state;
        // Serialize release and commit so a lost reply can never cause two servers to resume.
        match command {
            Command::BeginMigration => Ok("live/v1"),
            Command::Status(_) => Ok(Self::status(state)),
            Command::Load(mut transfer) => {
                if !matches!(*state, State::Waiting) {
                    return Ok(Self::status(state));
                }
                #[cfg(unix)]
                transfer.receive_snapshots()?;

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
                match &*state {
                    State::Running => return Ok("running"),
                    State::Loaded { transfer, .. } => transfer::resume(processor, transfer).await?,
                    State::Waiting | State::Released => {
                        anyhow::bail!("The successor has not loaded the conversation")
                    }
                }
                *state = State::Running;
                drop(slot);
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

    #[test]
    fn ag_delayed_transfer_cannot_reclaim_a_released_writer() -> Result<()> {
        let first = Epoch {
            source: 1,
            target: std::process::id(),
            generation: 1,
        };
        let second = Epoch {
            generation: 2,
            ..first
        };
        let mut slot = Slot::default();
        slot.accept(Some(first))?;
        slot.state = State::Released;
        slot.accept(Some(first))?;
        assert_eq!(Successor::status(&slot.state), "released");
        slot.accept(Some(second))?;
        assert!(slot.accept(Some(first)).is_err());
        assert!(slot.accept(None).is_err());
        slot.state = State::Running;
        assert!(
            slot.accept(Some(Epoch {
                generation: 3,
                ..first
            }))
            .is_err()
        );
        Ok(())
    }

    #[tokio::test(start_paused = true)]
    async fn ag_live_transfer_reconciles_slow_writers_independently() {
        let successor = Successor::default();
        let first = ThreadId::new();
        let second = ThreadId::new();
        let mut loading = successor.state(first).await;
        let reply = async { Successor::status(&successor.state(first).await.state) };
        tokio::pin!(reply);
        assert!(futures::poll!(reply.as_mut()).is_pending());
        tokio::time::advance(std::time::Duration::from_secs(21)).await;
        successor.state(second).await.state = State::Running;
        assert_eq!(
            Successor::status(&successor.state(second).await.state),
            "running"
        );
        loading.state = State::Released;
        drop(loading);
        assert_eq!(reply.await, "released");
    }
}
