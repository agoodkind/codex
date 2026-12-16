//! Selects persistent root threads for managed daemon recovery using normal resume semantics.
//! Only threads successfully persisted through the existing thread store become candidates.

use super::ThreadRequestProcessor;
use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use codex_thread_store::PersistContext;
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

    pub(super) fn accepts(&self, ticket: Option<uuid::Uuid>) -> bool {
        self.active() && Some(self.ticket) == ticket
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
        if config.parent_thread_id.is_some() || config.session_source.is_non_root_agent() {
            return false;
        }
        if let Some(ticket) = temporary {
            if !config.ephemeral || !self.thread_state_manager.has_subscribers(id).await {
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
        if config.ephemeral {
            return false;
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

    #[expect(
        clippy::await_holding_invalid_type,
        reason = "snapshot selection must be serialized against pending unloads"
    )]
    pub(crate) async fn daemon_recovery_snapshot(&self) -> RecoverySnapshot {
        let mut snapshot = RecoverySnapshot::default();
        for thread_id in self.thread_manager.list_thread_ids().await {
            let pending_unloads = self.pending_thread_unloads.lock().await;
            if pending_unloads.contains_key(&thread_id) {
                continue;
            }
            let Ok(thread) = self.thread_manager.get_thread(thread_id).await else {
                continue;
            };
            let config = thread.config_snapshot().await;
            if !config.ephemeral
                && config.parent_thread_id.is_none()
                && !config.session_source.is_non_root_agent()
            {
                let interrupted = thread.interrupted_turn().await;
                if let Err(err) = self
                    .thread_store
                    .persist_thread(thread_id, PersistContext::Standard)
                    .await
                {
                    warn!(%thread_id, %err, "skipping daemon restore for thread that could not be persisted");
                    continue;
                }
                snapshot.loaded.insert(thread_id.to_string());
                if let Some((turn_id, options, environment)) = interrupted {
                    snapshot.interrupted.insert(
                        thread_id.to_string(),
                        InterruptedTurn {
                            turn_id,
                            client_turn_id: options.client_turn_id,
                            output_schema: options.final_output_json_schema,
                            service_tier: options.service_tier,
                            cyber_access_program: options.cyber_access_program,
                            local_environment: Some((&environment).into()),
                        },
                    );
                }
            }
        }
        snapshot
    }
}
