//! [ag] Coordinate the daemon's pending work, approval journal and live replacement.

use super::MessageProcessor;
use codex_app_server_transport::daemon_recovery::RecoverySnapshot;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

impl MessageProcessor {
    // [ag] Wait for queued work and replies before updating the daemon.
    pub(crate) async fn idle_for_update(&self) -> bool {
        !self.thread_queue_processor.has_pending_work().await
            && !self.outgoing.has_pending_requests().await
    }

    // [ag] A thread can start a turn before its listener updates the running count.
    pub(crate) async fn wait_for_active_turns(self: Arc<Self>) {
        while self.thread_queue_processor.has_active_turns().await {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    pub(crate) async fn resume_queued_turns(&self) {
        self.thread_queue_processor.resume_queued_turns().await;
    }

    pub(super) fn include_pending_approvals(&self, snapshot: &mut RecoverySnapshot) {
        let approval_threads = self
            .thread_processor
            .thread_state_manager
            .daemon_threads
            .load_and_consume_pending_approvals(&self.thread_processor.config.codex_home, None);
        for thread_id in approval_threads {
            snapshot.loaded.insert(thread_id);
        }
    }

    // [ag] Only the private daemon socket accepts Code Mode values.
    pub(crate) async fn restore_cutover_threads(
        &self,
        mut snapshot: RecoverySnapshot,
        mut values: HashMap<String, Vec<u8>>,
        mut task_tools: HashMap<String, codex_config::TuiTools>,
        interrupted_at_ms: Option<u64>,
    ) {
        let restores = snapshot.loaded.into_iter().map(|thread_id| {
            let saved = snapshot.interrupted.remove(&thread_id);
            let checkpoint = values.remove(&thread_id);
            let tools = task_tools.remove(&thread_id);
            let review = snapshot.reviews.remove(&thread_id);
            let completion = self.thread_processor.pending_recovery.restoring(&thread_id);
            async move {
                let _completion = completion;
                let Ok(_permit) = self.turn_admission.admit() else {
                    tracing::warn!(%thread_id, "The daemon stopped accepting recovery requests");
                    return;
                };
                self.thread_processor
                    .restore_daemon_thread(
                        thread_id,
                        saved,
                        checkpoint,
                        tools,
                        review,
                        interrupted_at_ms,
                    )
                    .await;
            }
        });
        futures::future::join_all(restores).await;
    }
}

// [ag] Break the ThreadStateManager -> DaemonThreadsRuntime -> ThreadRequestProcessor cycle on drop.
impl Drop for MessageProcessor {
    fn drop(&mut self) {
        self.thread_processor
            .thread_state_manager
            .daemon_threads
            .unbind();
    }
}
