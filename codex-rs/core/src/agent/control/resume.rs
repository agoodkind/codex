//! Reopens an agent only when its runtime is absent, then returns its effective state.
//! Restores recorded ancestor ownership before loading a suspended descendant.

use super::LocalAgentControl;
use crate::CodexThread;
use crate::agent::types::LiveAgent;
use crate::codex_thread::ThreadConfigSnapshot;
use crate::config::Config;
use crate::thread_manager::LoadedSuspendedAgent;
use codex_protocol::ThreadId;
use codex_protocol::error::CodexErr;
use codex_protocol::error::CodexErrorDetails;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::protocol::SessionSource;
use codex_protocol::protocol::SubAgentSource;
use codex_thread_store::ReadThreadParams;
use std::collections::HashSet;
use std::sync::Arc;

impl LocalAgentControl {
    /// Load ancestors first so each child inherits its actual parent's runtime and permissions.
    pub(crate) async fn load_suspended_child(
        &self,
        root: &Arc<CodexThread>,
        child_id: ThreadId,
    ) -> CodexResult<LoadedSuspendedAgent> {
        let root_id = root.startup_metadata().thread_id;
        if child_id == root_id
            || !root
                .multi_agent_version()
                .is_some_and(MultiAgentVersion::uses_v2_runtime)
        {
            return Err(CodexErr::InvalidRequest(
                "expected a named V2 descendant".to_owned(),
            ));
        }
        let state = self.runtime.upgrade()?;
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        let mut id = child_id;
        while id != root_id {
            if !visited.insert(id) {
                return Err(CodexErr::InvalidRequest(
                    "cycle in stored agent ancestry".into(),
                ));
            }
            let stored = state
                .read_stored_thread(ReadThreadParams {
                    thread_id: id,
                    include_archived: false,
                    include_history: false,
                })
                .await?;
            let SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
                parent_thread_id,
                agent_path: Some(path),
                ..
            }) = &stored.source
            else {
                return Err(CodexErr::InvalidRequest(format!(
                    "thread {id} is not a named child of {root_id}"
                )));
            };
            if stored
                .parent_thread_id
                .is_some_and(|parent| parent != *parent_thread_id)
                || stored
                    .agent_path
                    .as_deref()
                    .is_some_and(|name| name != path.as_str())
            {
                return Err(CodexErr::InvalidRequest(format!(
                    "inconsistent stored ancestry for {id}"
                )));
            }
            chain.push(id);
            id = *parent_thread_id;
        }
        chain.reverse();
        let mut thread = Arc::clone(root);
        let mut residency = None;
        for id in chain {
            let config = thread.session.get_config().await;
            // Usually root resume registered the name from the graph. This also handles
            // stores without a graph, using the same identity restoration path.
            self.restore_agent_identities(&config, &state, vec![id])
                .await;
            let config = config.as_ref().clone();
            let pin = self
                .ensure_v2_agent_loaded(config, id, Some(thread))
                .await?;
            thread = state.get_thread(id).await?;
            // Allow an idle ancestor to give up its slot while its child reloads at capacity.
            if id == child_id {
                residency = pin;
            }
        }
        Ok(LoadedSuspendedAgent {
            thread,
            _residency: residency,
        })
    }

    // [ag] Temporary children have no rollout or graph record. Validate the
    // checkpoint against the live parent before reserving a name or a slot.
    pub(crate) async fn load_temporary_child(
        &self,
        root: &Arc<CodexThread>,
        child_id: ThreadId,
        history: Arc<Vec<codex_history::RolloutItem>>,
        developer_instructions: Option<String>,
    ) -> CodexResult<LoadedSuspendedAgent> {
        use crate::thread_manager::ResumeThreadWithHistoryOptions;
        use codex_history::InitialHistory;
        use codex_history::ResumedHistory;
        use codex_history::RolloutItem;
        use codex_protocol::protocol::AgentStatus;

        let invalid = || {
            CodexErr::InvalidRequest(format!(
                "Cannot restore temporary child {child_id} under this parent"
            ))
        };
        let state = self.runtime.upgrade()?;
        let membership = self.runtime.admit_start()?;
        let Some(RolloutItem::SessionMeta(line)) = history.first() else {
            return Err(invalid());
        };
        let meta = &line.meta;
        let SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
            parent_thread_id,
            depth,
            agent_path,
            agent_nickname,
            agent_role,
        }) = meta.source.clone()
        else {
            return Err(invalid());
        };
        let version = meta.multi_agent_version.ok_or_else(invalid)?;
        if !root.config_snapshot().await.ephemeral
            || meta.id != child_id
            || meta.session_id != root.session.session_id()
            || meta.parent_thread_id != Some(parent_thread_id)
            || root.multi_agent_version() != Some(version)
            || state.get_thread(child_id).await.is_ok()
        {
            return Err(invalid());
        }
        let parent = state.get_thread(parent_thread_id).await?;
        let parent_settings = parent.thread_settings_snapshot().await;
        let mut config = parent.session.get_config().await.as_ref().clone();
        if !config.ephemeral || parent.agent_tree_id() != root.agent_tree_id() {
            return Err(invalid());
        }
        let status = history.iter().rev().find_map(|item| {
            item.event_msg()
                .and_then(crate::agent::status::agent_status_from_event)
        });
        let initial_history = InitialHistory::Resumed(ResumedHistory {
            history_revision: None,
            conversation_id: child_id,
            rollout_path: None,
            history,
        });
        let settings = initial_history
            .resumed_thread_settings()
            .ok_or_else(invalid)?;
        if parent_settings.cwd != settings.cwd
            || parent_settings.permission_profile != settings.permission_profile
            || parent_settings.approval_policy != settings.approval_policy
            || parent_settings.approvals_reviewer != settings.approvals_reviewer
            || config.model_provider_id != settings.model_provider_id
        {
            return Err(invalid());
        }
        config.model = Some(settings.model.clone());
        config.base_instructions = None;
        config.developer_instructions = developer_instructions;
        let limit = self.runtime.subagent_limit(&config, version);
        let mut reservation = self.runtime.registry.reserve_spawn_slot(limit)?;
        let (session_source, mut metadata) = self.prepare_thread_spawn(
            &mut reservation,
            &config,
            parent_thread_id,
            depth,
            agent_path,
            agent_role,
            agent_nickname,
        )?;
        let slot = if version.uses_v2_runtime() {
            Some(
                self.reserve_v2_residency_slot(&state, &config, &membership, child_id)
                    .await?,
            )
        } else {
            None
        };
        let restored = state
            .resume_thread_with_history_with_source(ResumeThreadWithHistoryOptions {
                config,
                request_country: parent.config_snapshot().await.request_country,
                prompt_cache_key: None,
                initial_history,
                agent_control: self.clone(),
                session_source: session_source.clone(),
                parent_thread_id: Some(parent_thread_id),
                environment_selections: None,
                inherited_environments: Some(parent.session.inherited_environment_snapshot().await),
                inherited_instructions: Some(parent.session.inherited_instructions().await),
                inherited_exec_policy: Some(Arc::clone(&parent.session.services.exec_policy)),
                client_mcp_extensions: None,
                required_session_id: Some(root.session.session_id()),
            })
            .await?;
        let thread = restored.thread;
        let pin = self.runtime.pin_v2_residency(&thread).await?;
        metadata.agent_id = Some(child_id);
        reservation.commit(metadata.clone());
        if let Some(slot) = slot {
            slot.commit();
        }
        match status {
            Some(
                status @ (AgentStatus::Errored(_)
                | AgentStatus::Completed(_)
                | AgentStatus::Interrupted),
            ) => {
                thread.restore_temporary_status(status);
            }
            Some(AgentStatus::Running) if version == MultiAgentVersion::V1 => {
                self.maybe_start_completion_watcher(
                    child_id,
                    Some(session_source),
                    child_id.to_string(),
                    metadata.agent_path,
                );
            }
            _ => {}
        }
        state.notify_thread_created(child_id);
        Ok(LoadedSuspendedAgent {
            thread,
            _residency: pin,
        })
    }

    // [ag] Reopen only this transferred V1 child and its actual ancestors. The
    // ordinary recursive resume would also start watchers for unrelated siblings.
    pub(crate) async fn load_legacy_child_for_update(
        &self,
        root: &Arc<CodexThread>,
        child_id: ThreadId,
    ) -> CodexResult<LoadedSuspendedAgent> {
        let state = self.runtime.upgrade()?;
        let root_id = root.startup_metadata().thread_id;
        let mut id = child_id;
        let mut visited = HashSet::new();
        let mut chain = Vec::new();
        while id != root_id {
            if !visited.insert(id) {
                return Err(CodexErr::InvalidRequest(
                    "cycle in V1 agent ancestry".into(),
                ));
            }
            let stored = state
                .read_stored_thread(ReadThreadParams {
                    thread_id: id,
                    include_archived: false,
                    include_history: false,
                })
                .await?;
            let SessionSource::SubAgent(SubAgentSource::ThreadSpawn {
                parent_thread_id, ..
            }) = &stored.source
            else {
                return Err(CodexErr::InvalidRequest(format!(
                    "thread {id} is not a child of {root_id}"
                )));
            };
            if stored
                .parent_thread_id
                .is_some_and(|parent| parent != *parent_thread_id)
            {
                return Err(CodexErr::InvalidRequest(format!(
                    "inconsistent stored parent of {id}"
                )));
            }
            id = *parent_thread_id;
            chain.push(stored);
        }
        if chain.is_empty() {
            return Err(CodexErr::InvalidRequest("expected a V1 child".into()));
        }
        let mut thread = Arc::clone(root);
        for stored in chain.into_iter().rev() {
            let id = stored.thread_id;
            let parent = thread.startup_metadata().thread_id;
            thread = if let Ok(loaded) = state.get_thread(id).await {
                loaded
            } else {
                let mut config = thread.session.get_config().await.as_ref().clone();
                if config.model_provider_id != stored.model_provider {
                    return Err(CodexErr::InvalidRequest(format!(
                        "V1 provider changed for {id}"
                    )));
                }
                if let Some(model) = stored.model {
                    config.model = Some(model);
                }
                config.model_reasoning_effort = stored.reasoning_effort;
                Box::pin(self.resume_single_agent_from_rollout(
                    config,
                    id,
                    stored.source,
                    root.session.session_id(),
                ))
                .await?
                .0
            };
            if thread.agent_tree_id() != root.agent_tree_id()
                || thread.multi_agent_version() != Some(MultiAgentVersion::V1)
                || thread.session_source().parent_thread_id() != Some(parent)
            {
                return Err(CodexErr::InvalidRequest(format!(
                    "V1 child {id} changed owner"
                )));
            }
        }
        Ok(LoadedSuspendedAgent {
            thread,
            _residency: None,
        })
    }

    pub(crate) async fn resume_agent(
        &self,
        config: Config,
        thread_id: ThreadId,
        source: SessionSource,
    ) -> CodexResult<(LiveAgent, ThreadConfigSnapshot)> {
        let manager = self.runtime.upgrade()?;
        let thread = match manager.get_thread(thread_id).await {
            Ok(thread) if thread.session.session_id() == self.session_id() => thread,
            Ok(_) => return Err(CodexErr::ThreadNotFound(thread_id)),
            Err(err) if matches!(err.details(), CodexErrorDetails::ThreadNotFound(_)) => {
                Box::pin(self.resume_agent_tree_from_rollout(
                    config,
                    thread_id,
                    source,
                    self.session_id(),
                ))
                .await?
            }
            Err(err) => return Err(err),
        };
        let agent = LiveAgent {
            thread_id,
            metadata: self.get_agent_metadata(thread_id).unwrap_or_default(),
            status: thread.agent_status().await,
        };
        let config = thread.config_snapshot().await;
        Ok((agent, config))
    }
}
