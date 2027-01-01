//! [ag] Fork additions to `thread_queue_processor`.

use super::*;

mod projection; // [ag]
pub(super) use projection::delegated_queued_submission;

impl ThreadQueueRequestProcessor {
    // [ag] After cancellation, retry prompts that could not start during the pause.
    pub(crate) async fn resume_queued_turns(&self) {
        let Some(queue) = &self.service else {
            return;
        };
        for id in self.thread_manager.list_thread_ids().await {
            match queue.list_page(id, 0, 1).await {
                Ok(items) if items.is_empty() => continue,
                Err(error) => {
                    tracing::warn!(%error, "Cannot check queued prompts after canceling a daemon update");
                    continue;
                }
                Ok(_) => {}
            }
            if let Ok(thread) = self.thread_manager.get_thread(id).await
                && !matches!(
                    thread.agent_status().await,
                    codex_protocol::protocol::AgentStatus::Interrupted
                )
            {
                thread
                    .emit_thread_idle_lifecycle_if_idle(
                        codex_extension_api::ThreadIdleCause::Completed,
                    )
                    .await;
            }
        }
    }

    // [ag] Persisted prompts can resume after a restart. Running turns must finish first.
    pub(crate) async fn has_active_turns(&self) -> bool {
        for id in self.thread_manager.list_thread_ids().await {
            let Ok(thread) = self.thread_manager.get_thread(id).await else {
                return true;
            };
            if thread.has_active_turn().await {
                return true;
            }
        }
        false
    }

    // [ag] Defer updates when work remains or a queue check fails.
    pub(crate) async fn has_pending_work(&self) -> bool {
        for id in self.thread_manager.list_thread_ids().await {
            let Ok(thread) = self.thread_manager.get_thread(id).await else {
                return true;
            };
            if thread.has_active_turn().await {
                return true;
            }
            if let Some(queue) = &self.service {
                match queue.list_page(id, 0, 1).await {
                    Ok(items) if items.is_empty() => {}
                    Ok(_) => return true,
                    Err(error) => {
                        tracing::warn!(%error, "Cannot check queued prompts before a daemon update");
                        return true;
                    }
                }
            }
        }
        false
    }
}
