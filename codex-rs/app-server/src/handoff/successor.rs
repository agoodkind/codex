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
    Load(Box<Transfer>),
    Resume(ThreadId),
    Discard(ThreadId),
}

enum State {
    Loaded {
        transfer: Box<Transfer>,
        _queue: Option<OwnedMutexGuard<()>>,
    },
    Running,
}

#[derive(Clone, Default)]
pub(crate) struct Successor(Arc<Mutex<HashMap<ThreadId, State>>>);

impl Successor {
    pub(crate) async fn command(&self, processor: &MessageProcessor, request: &str) -> String {
        if request == "transfer:version" {
            return super::version();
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
        let mut states = self.0.lock().await;
        match command {
            Command::Load(transfer) => {
                let id = transfer.id;
                ensure!(
                    !states.contains_key(&id),
                    "Conversation was already transferred"
                );
                let queue = match processor.thread_queue_processor.service.as_ref() {
                    Some(service) => Some(service.dispatch_guard(id).await),
                    None => None,
                };
                transfer::load(processor, &transfer).await?;
                states.insert(
                    id,
                    State::Loaded {
                        transfer,
                        _queue: queue,
                    },
                );
                Ok("loaded")
            }
            Command::Resume(id) => {
                match states.get(&id) {
                    Some(State::Running) => return Ok("running"),
                    Some(State::Loaded { transfer, .. }) => {
                        transfer::resume(processor, transfer).await?
                    }
                    None => anyhow::bail!("The successor has not loaded the conversation"),
                }
                states.insert(id, State::Running);
                drop(states);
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
                match states.get(&id) {
                    Some(State::Running) => return Ok("running"),
                    Some(State::Loaded { .. }) => transfer::discard(processor, id).await?,
                    None => {}
                }
                states.remove(&id);
                Ok("released")
            }
        }
    }
}
