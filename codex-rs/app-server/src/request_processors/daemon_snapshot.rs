//! Selects persistent root threads for managed daemon recovery using normal resume semantics.
//! Only threads successfully persisted through the existing thread store become candidates.

use super::ThreadRequestProcessor;
use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use codex_app_server_transport::daemon_recovery::UpgradeContext;
use codex_core::CodexThread;
use codex_core::ThreadConfigSnapshot;
use codex_protocol::ThreadId;
use codex_thread_store::PersistContext;
use codex_turn_recovery::Checkpoint;
use serde_json::json;

#[path = "daemon_evidence.rs"]
pub(super) mod evidence;
use tracing::warn;

// [ag] A same-user control request reserves only this temporary session.
// Keep it in memory long enough for launch and one rollback.
pub(crate) struct TemporaryRestart {
    ticket: uuid::Uuid,
    pub(crate) until: tokio::time::Instant,
}

impl TemporaryRestart {
    pub(crate) fn active(&self) -> bool {
        tokio::time::Instant::now() < self.until
    }

    pub(super) fn active_ticket(&self) -> Option<uuid::Uuid> {
        self.active().then_some(self.ticket)
    }
}

impl ThreadRequestProcessor {
    // [ag] A CLI restart cannot resume an unsaved chat after the last subscriber leaves.
    pub(crate) async fn save_for_client_restart(
        &self,
        id: codex_protocol::ThreadId,
        temporary: Option<uuid::Uuid>,
    ) -> bool {
        let Ok(thread) = self.thread_manager.get_thread(id).await else {
            return false;
        };
        let config = thread.config_snapshot().await;
        let Some(action) = Checkpoint::select(
            config.parent_thread_id.is_some(),
            config.session_source.is_non_root_agent(),
            config.ephemeral,
            temporary.is_some(),
        ) else {
            return false;
        };
        if let (Checkpoint::ReserveTemporary, Some(ticket)) = (action, temporary) {
            if !self.thread_state_manager.has_subscribers(id).await {
                return false;
            }
            let pending = self.pending_thread_unloads.lock().await;
            if pending.contains_key(&id) {
                return false;
            }
            thread.thread_extension_data().insert(TemporaryRestart {
                ticket,
                until: tokio::time::Instant::now() + std::time::Duration::from_secs(300),
            });
            return true;
        }
        if let Err(error) = self
            .thread_store
            .persist_thread(id, PersistContext::Standard)
            .await
        {
            warn!(%id,%error,"Could not save chat before terminal update");
            return false;
        }
        true
    }

    pub(crate) async fn daemon_recovery_snapshot(&self) -> RecoverySnapshot {
        if let Err(err) = self
            .thread_state_manager
            .daemon_threads
            .save_pending_approvals(&self.config.codex_home, None)
            .await
        {
            warn!(%err, "Could not save pending chat-tool approvals during daemon snapshot");
        }
        let mut snapshot = RecoverySnapshot::default();
        for id in self.thread_manager.list_thread_ids().await {
            if let Err(err) = self.capture_root(id, &mut snapshot, None).await {
                warn!(%id, %err, "Skipping a thread that Codex could not save");
            }
        }
        snapshot
    }

    #[expect(
        clippy::await_holding_invalid_type,
        reason = "snapshot selection must be serialized against pending unloads"
    )]
    async fn capture_root(
        &self,
        id: ThreadId,
        snapshot: &mut RecoverySnapshot,
        update_id: Option<&str>,
    ) -> anyhow::Result<Option<uuid::Uuid>> {
        let pending_unloads = self.pending_thread_unloads.lock().await;
        if pending_unloads.contains_key(&id) {
            return Ok(None);
        }
        let Ok(thread) = self.thread_manager.get_thread(id).await else {
            return Ok(None);
        };
        let config = thread.config_snapshot().await;
        if Checkpoint::select(
            config.parent_thread_id.is_some(),
            config.session_source.is_non_root_agent(),
            config.ephemeral,
            false,
        )
        .is_none()
        {
            return Ok(None);
        }
        let interrupted = thread.interrupted_turn().await;
        self.thread_store
            .persist_thread(id, PersistContext::Standard)
            .await?;
        drop(pending_unloads);
        snapshot.loaded.insert(id.to_string());
        let upgrade = if let Some(update_id) = update_id {
            Some(self.upgrade_context(update_id, id, &thread, &config).await)
        } else {
            None
        };
        if let Some((turn_id, options, environment)) = interrupted {
            snapshot.interrupted.insert(
                id.to_string(),
                InterruptedTurn {
                    turn_id,
                    client_turn_id: options.client_turn_id,
                    output_schema: options.final_output_json_schema,
                    service_tier: options.service_tier,
                    cyber_access_program: options.cyber_access_program,
                    local_environment: Some((&environment).into()),
                    upgrade,
                },
            );
        } else if let Some(review) = upgrade {
            snapshot.reviews.insert(id.to_string(), review);
        }
        Ok(Some(thread.agent_tree_id()))
    }

    async fn upgrade_context(
        &self,
        update_id: &str,
        id: ThreadId,
        thread: &CodexThread,
        config: &ThreadConfigSnapshot,
    ) -> UpgradeContext {
        let state = self.thread_state_manager.thread_state(id).await;
        let turn = state.lock().await.active_turn_snapshot();
        let requests = self.outgoing.pending_requests_for_thread(id).await;
        let operations = evidence::operations(thread, turn.as_ref(), &requests).await;
        UpgradeContext {
            update_id: update_id.to_owned(),
            thread_id: id.to_string(),
            settings: json!({
                "cwd": config.cwd(), "model": config.model,
                "reasoning_effort": config.reasoning_effort, "mode": config.collaboration_mode.mode,
                "approval_policy": config.approval_policy,
                "permissions": config.permission_profile,
            }),
            operations,
            children: Vec::new(),
        }
    }
}
