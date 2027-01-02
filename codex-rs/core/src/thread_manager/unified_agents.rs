//! [ag] Select a worker runtime for the fork without changing upstream history readers.
use super::*;
use codex_child_policy::runtime;

#[derive(Clone, Copy)]
pub(crate) struct UnifiedAgents;

impl ThreadManager {
    /// Use V2 for ordinary conversations and retain existing V3 workers on resume.
    pub fn with_unified_subagents(mut self) -> Self {
        let Some(state) = Arc::get_mut(&mut self.state) else {
            unreachable!("configure subagents before sharing the thread manager");
        };
        state.unified_agents = Some(UnifiedAgents);
        self
    }
}

impl ThreadManagerState {
    /// Verify the saved version and owner when a child lacks a task path.
    /// A session can contain both legacy V1 children and V2 workers.
    pub(crate) async fn read_agent_identity(
        &self,
        thread_id: ThreadId,
        root: Option<ThreadId>,
    ) -> CodexResult<Option<StoredThread>> {
        let thread = self
            .read_stored_thread(ReadThreadParams {
                thread_id,
                include_archived: true,
                include_history: false,
            })
            .await?;
        if self.unified_agents.is_none()
            || thread.agent_path.is_some()
            || thread.source.get_agent_path().is_some()
        {
            return Ok(Some(thread));
        }

        let meta = self
            .thread_store
            .read_session_meta(LoadThreadHistoryParams {
                thread_id,
                include_archived: true,
            })
            .await
            .map_err(|err| {
                CodexErr::Fatal(format!(
                    "failed to read agent metadata for {thread_id}: {err}"
                ))
            })?;
        if !meta
            .multi_agent_version
            .is_some_and(MultiAgentVersion::uses_v2_runtime)
        {
            return Ok(None);
        }
        let Some(parent) = thread.parent_thread_id else {
            return Err(CodexErr::ThreadNotFound(thread_id));
        };
        if meta.id != thread_id
            || Some(meta.session_id) != root.map(SessionId::from)
            || meta.source.parent_thread_id() != Some(parent)
            || meta.parent_thread_id.is_some_and(|id| id != parent)
            || thread.source.parent_thread_id() != Some(parent)
        {
            return Err(CodexErr::InvalidRequest(format!(
                "inconsistent stored ownership for {thread_id}"
            )));
        }
        Ok(Some(thread))
    }
}

impl UnifiedAgents {
    pub(crate) fn for_turn(
        &self,
        config: &Config,
        model: Option<MultiAgentVersion>,
        selected: MultiAgentVersion,
    ) -> MultiAgentVersion {
        runtime::for_turn(config.agents_enabled, model, selected)
    }

    pub(crate) fn select(
        &self,
        config: &Config,
        history: &InitialHistory,
        source: Option<&SessionSource>,
        inherited: Option<MultiAgentVersion>,
        model: Option<MultiAgentVersion>,
    ) -> MultiAgentVersion {
        runtime::select(
            config.agents_enabled,
            matches!(history, InitialHistory::Resumed(_)),
            source,
            inherited,
            model,
        )
    }
}
