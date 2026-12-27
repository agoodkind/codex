//! [ag] Stage recovery on the verified successor. Only promotion can start recovery.

use super::Router;
use super::bridge;
use super::transfer::Transfer;
use crate::message_processor::MessageProcessor;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use codex_app_server_transport::send_turn_snapshot;
use codex_app_server_transport::take_turn_snapshot;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::time::Duration;
use uuid::Uuid;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Checkpoint {
    target: u32,
    saved: RecoverySnapshot,
    #[serde(skip)]
    inspect: std::collections::BTreeSet<String>,
    // [ag] Only this private, in-memory checkpoint can contain terminal credentials.
    #[serde(default)]
    task_tools: HashMap<String, codex_config::TuiTools>,
    temporary: Vec<Transfer>,
    values: HashMap<String, Vec<u8>>,
    children: HashMap<ThreadId, Vec<u8>>,
}

impl Checkpoint {
    fn exclude(&mut self, owners: &HashSet<String>) {
        let pending = self
            .saved
            .loaded
            .iter()
            .filter(|id| !owners.contains(*id))
            .cloned()
            .collect();
        self.saved.retain_threads(&pending);
        self.temporary
            .retain(|item| !owners.contains(&item.id.to_string()));
        self.children
            .retain(|id, _| !owners.contains(&id.to_string()));
        self.values.retain(|id, _| !owners.contains(id));
        self.task_tools.retain(|id, _| pending.contains(id));
    }

    fn interrupted(&self) -> usize {
        self.saved.interrupted.len() + self.saved.reviews.len() + self.temporary.len()
    }
}

impl Router {
    pub(super) fn pull_recovery_enabled(processor: &MessageProcessor) -> bool {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(recovery) = processor
            .thread_processor
            .thread_state_manager
            .recovery
            .get()
        {
            return recovery.uses_history();
        }
        false
    }

    pub(super) async fn stage_checkpoint(&self, processor: &MessageProcessor) {
        match tokio::time::timeout(
            Duration::from_millis(600),
            self.export_checkpoint(processor),
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(_)) => tracing::warn!("Could not stage the daemon recovery snapshot"),
            Err(_) => tracing::warn!("The daemon recovery snapshot timed out"),
        }
    }

    async fn export_checkpoint(&self, processor: &MessageProcessor) -> Result<()> {
        let Some(epoch) = self.epoch else {
            return Ok(());
        };
        let threads = &processor.thread_processor;
        let update = format!("{}-{}", epoch.source, epoch.target);
        let saved = threads.daemon_cutover_snapshot(&update).await?;
        let mut temporary = Vec::new();
        let mut task_tools = HashMap::new();
        let mut values = HashMap::new();
        let mut children = threads.thread_manager.update_stores().await;
        for id in threads.thread_manager.list_thread_ids().await {
            let Ok(thread) = threads.thread_manager.get_thread(id).await else {
                continue;
            };
            if !saved.loaded.contains(&id.to_string()) {
                let config = thread.config_snapshot().await;
                if config.session_source.is_non_root_agent() {
                    if !config.ephemeral
                        && let Ok(Some(bytes)) = thread.code_mode_snapshot_for_update().await
                    {
                        children.insert(id, bytes);
                    }
                    continue;
                }
                if !config.ephemeral {
                    continue;
                }
                let Some(chat) = Transfer::capture(&thread, true).await else {
                    continue;
                };
                chat.send_snapshots(&self.path).await?;
                temporary.push(chat);
            } else if let Some(tools) =
                codex_config::TuiTools::from_session(&thread.config().await.config_layer_stack)
            {
                task_tools.insert(id.to_string(), tools);
            }
            match thread.code_mode_snapshot_for_update().await {
                Ok(Some(bytes)) => {
                    values.insert(id.to_string(), bytes);
                }
                Ok(None) => {}
                Err(_) => tracing::warn!(%id, "Could not snapshot Code Mode for this conversation"),
            }
        }
        let checkpoint = Checkpoint {
            target: epoch.target,
            saved,
            inspect: Default::default(),
            task_tools,
            temporary,
            values,
            children,
        };
        let bytes = serde_json::to_vec(&checkpoint)?;
        let mut tickets = Vec::new();
        for chunk in bytes.chunks(8 * 1024 * 1024) {
            let id = Uuid::now_v7();
            send_turn_snapshot(&self.path, id, chunk).await?;
            tickets.push(id);
        }
        let command = format!("transfer:checkpoint:{}", serde_json::to_string(&tickets)?);
        ensure!(
            bridge::command(&self.path, command).await? == "staged",
            "The successor rejected the recovery snapshot"
        );
        threads
            .thread_manager
            .retain_update_stores(checkpoint.children)
            .await;
        Ok(())
    }

    pub(super) async fn receive_checkpoint(&self, tickets: &str) -> String {
        match Self::decode_checkpoint(tickets) {
            Ok(checkpoint) => {
                *self.checkpoint.lock().await = Some(checkpoint);
                "staged".into()
            }
            Err(_) => "failed".into(),
        }
    }

    fn decode_checkpoint(tickets: &str) -> Result<Checkpoint> {
        let mut bytes = Vec::new();
        for id in serde_json::from_str::<Vec<Uuid>>(tickets)? {
            bytes.extend(take_turn_snapshot(id)?);
        }
        let mut checkpoint: Checkpoint = serde_json::from_slice(&bytes)?;
        ensure!(
            checkpoint.target == std::process::id(),
            "The recovery snapshot addresses another daemon"
        );
        for chat in &mut checkpoint.temporary {
            chat.receive_snapshots()?;
        }
        Ok(checkpoint)
    }

    async fn owners(&self, processor: &MessageProcessor) -> HashSet<String> {
        let mut owners = self.incoming.committed().await;
        owners.extend(
            processor
                .thread_processor
                .thread_manager
                .list_thread_ids()
                .await
                .iter()
                .map(ThreadId::to_string),
        );
        owners
    }

    async fn pending_recovery(&self) -> tokio::sync::MutexGuard<'_, Option<Checkpoint>> {
        let mut pending = self.checkpoint.lock().await;
        if let Some(candidates) = self.candidates.lock().await.as_ref() {
            let checkpoint = pending.get_or_insert_with(|| Checkpoint {
                target: std::process::id(),
                ..Default::default()
            });
            candidates.merge(&mut checkpoint.saved);
        }
        pending
    }

    pub(super) async fn cutover_counts(&self, processor: &MessageProcessor) -> String {
        let owners = self.owners(processor).await;
        let transferred = self.incoming.committed().await.len();
        let mut pending = self.pending_recovery().await;
        let interrupted = pending.as_mut().map(|checkpoint| {
            checkpoint.exclude(&owners);
            checkpoint.interrupted()
        });
        serde_json::json!([transferred, interrupted]).to_string()
    }

    // [ag] Reconnecting clients can reopen a saved chat as soon as the public
    // socket accepts connections. Only exclude owners from before that point.
    pub(crate) async fn prepare_recovery(&self, processor: &MessageProcessor) {
        let owners = self.owners(processor).await;
        let children = {
            let mut pending = self.pending_recovery().await;
            let checkpoint = pending.get_or_insert_with(Checkpoint::default);
            checkpoint.exclude(&owners);
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            if let Some(recovery) = processor
                .thread_processor
                .thread_state_manager
                .recovery
                .get()
            {
                checkpoint.inspect = recovery
                    .prepare(&owners)
                    .into_iter()
                    .filter(|id| !checkpoint.saved.loaded.contains(id))
                    .collect();
            }
            let mut pending_ids = checkpoint.saved.loaded.clone();
            pending_ids.extend(checkpoint.inspect.iter().cloned());
            processor
                .thread_processor
                .pending_recovery
                .register(&pending_ids);
            std::mem::take(&mut checkpoint.children)
        };
        processor
            .thread_processor
            .thread_manager
            .retain_update_stores(children)
            .await;
    }

    pub(crate) async fn restore_checkpoint(&self, processor: &MessageProcessor) {
        let interrupted_at_ms = self
            .candidates
            .lock()
            .await
            .take()
            .and_then(|batch| batch.interrupted_at_ms);
        let Some(mut checkpoint) = self.checkpoint.lock().await.take() else {
            return;
        };
        for chat in checkpoint.temporary {
            let id = chat.id;
            if super::transfer::load(processor, &chat).await.is_err() {
                tracing::warn!(%id, "Could not reopen the temporary conversation after the update");
                continue;
            }
            if let Some(bytes) = checkpoint.values.remove(&id.to_string())
                && let Ok(thread) = processor
                    .thread_processor
                    .thread_manager
                    .get_thread(id)
                    .await
                && thread.restore_code_mode_for_update(bytes).await.is_err()
            {
                tracing::warn!(%id, "Could not restore temporary Code Mode values");
            }
        }
        let saved = processor.restore_cutover_threads(
            checkpoint.saved,
            checkpoint.values,
            checkpoint.task_tools,
            interrupted_at_ms,
        );
        let background = futures::future::join_all(checkpoint.inspect.into_iter().map(|id| {
            let threads = &processor.thread_processor;
            async move {
                let _completion = threads.pending_recovery.restoring(&id);
                if let Ok(_permit) = processor.turn_admission.admit() {
                    threads.recover_from_history(&id, None).await;
                }
            }
        }));
        tokio::join!(saved, background);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_cutover_excludes_running_threads_and_rejects_empty_snapshots() -> anyhow::Result<()> {
        let mut pending = Checkpoint {
            target: std::process::id(),
            inspect: Default::default(),
            children: HashMap::new(),
            saved: RecoverySnapshot {
                loaded: ["finished".into(), "pending".into()].into(),
                ..Default::default()
            },
            task_tools: ["finished", "pending"]
                .into_iter()
                .map(|id| {
                    (
                        id.to_owned(),
                        codex_config::TuiTools::new(1, format!("Bearer {}", Uuid::new_v4())),
                    )
                })
                .collect(),
            temporary: Vec::new(),
            values: [("finished".into(), vec![1]), ("pending".into(), vec![2])].into(),
        };
        pending.exclude(&HashSet::from(["finished".to_owned()]));
        assert_eq!(pending.saved.loaded, ["pending".into()].into());
        assert_eq!(pending.values, [("pending".into(), vec![2])].into());
        assert_eq!(pending.task_tools.keys().collect::<Vec<_>>(), ["pending"]);
        assert!(Router::decode_checkpoint("[]").is_err());
        Ok(())
    }
}
