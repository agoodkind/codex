//! [ag] Fork additions to `shutdown`.

use super::*;

impl ThreadManager {
    /// [ag] Preserve an idle child's queued results until its root transfers.
    /// Other session types use the normal update shutdown checks.
    pub async fn try_evict_v2_thread_for_update(
        &self,
        thread: Arc<CodexThread>,
    ) -> CodexResult<Option<crate::ThreadEvictionOutcome>> {
        if self.state.agent_control_factory.is_some()
            || !thread
                .multi_agent_version()
                .is_some_and(codex_protocol::protocol::MultiAgentVersion::uses_v2_runtime)
            || !matches!(
                thread.session_source(),
                codex_protocol::protocol::SessionSource::SubAgent(_)
            )
        {
            return Ok(None);
        }
        let Ok(membership) = thread.session.services.local_agent_runtime.admit_start() else {
            return Ok(Some(crate::ThreadEvictionOutcome::Busy));
        };
        self.state
            .evict_v2_thread(
                thread,
                &membership,
                crate::ThreadEvictionPolicy::PreserveSessionState,
                /*for_update*/ true,
            )
            .await
            .map(Some)
    }
}
