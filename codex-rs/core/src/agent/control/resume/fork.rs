//! [ag] Fork additions to `resume`.

use super::*;

impl LocalAgentControl {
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
        {
            return Err(invalid());
        }
        crate::agent::child_config::fork::select_account(&mut config, &settings.model_provider_id)
            .map_err(CodexErr::InvalidRequest)?;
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
}
