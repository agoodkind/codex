//! [ag] Restore child Code Mode values before registration and release them after startup.

use super::AgentStatus;
use super::CodexErr;
use super::CodexResult;
use super::CodexThread;
use super::Session;
use super::SessionStartupGuard;
use super::ThreadId;
use super::ThreadManager;
use super::ThreadManagerState;
use codex_child_policy::stores::PendingResume;
use codex_child_policy::stores::RetainedStores;
use codex_child_policy::stores::has_loaded_root;
use std::collections::HashMap;
use tokio::sync::Mutex;

pub(super) type UpdateStores = Mutex<RetainedStores>;

impl ThreadManager {
    pub async fn retain_update_stores(&self, stores: HashMap<ThreadId, Vec<u8>>) {
        self.state.update_stores.lock().await.retain(stores);
    }

    pub async fn update_stores(&self) -> HashMap<ThreadId, Vec<u8>> {
        self.state.update_stores.lock().await.snapshot()
    }
}

impl ThreadManagerState {
    /// An update can detach a completed child after its root unloads and the successor
    /// acknowledges the current store. A failed export keeps the child resident.
    pub(crate) async fn must_retain_store(&self, thread: &CodexThread, for_update: bool) -> bool {
        if !thread.session.services.code_mode_service.has_executed() {
            return false;
        }
        if !for_update || !matches!(thread.agent_status().await, AgentStatus::Completed(_)) {
            return true;
        }
        if has_loaded_root(
            thread.agent_tree_id(),
            self.threads
                .read()
                .await
                .values()
                .map(|other| (other.agent_tree_id(), other.session_source())),
        ) {
            return true;
        }
        let Ok(Some(bytes)) = thread.code_mode_snapshot_for_update().await else {
            return true;
        };
        !self
            .update_stores
            .lock()
            .await
            .acknowledges(thread.session.thread_id, &bytes)
    }

    pub(super) async fn restore_update_store(
        &self,
        session: &Session,
        is_resumed_thread: bool,
        startup_guard: Option<SessionStartupGuard>,
    ) -> CodexResult<(Option<SessionStartupGuard>, Option<PendingResume>)> {
        if !is_resumed_thread {
            return Ok((startup_guard, None));
        }
        let (resume, saved_store) = self
            .update_stores
            .lock()
            .await
            .begin_resume(session.thread_id());
        if let Some(bytes) = saved_store
            && session
                .services
                .code_mode_service
                .restore_store(bytes)
                .await
                .is_err()
        {
            if let Some(startup_guard) = startup_guard {
                startup_guard.cleanup().await;
            }
            return Err(CodexErr::InvalidRequest(
                "Cannot restore the child conversation's Code Mode values".into(),
            ));
        }
        Ok((startup_guard, Some(resume)))
    }

    pub(super) async fn finish_update_store(&self, resume: Option<PendingResume>) {
        if let Some(resume) = resume {
            self.update_stores.lock().await.finish_resume(resume);
        }
    }
}
