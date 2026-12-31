//! [ag] Fork additions to `codex_thread`.

use super::*;

/// [ag] This fork inherits history from a different provider.
pub struct ProviderChanged;

#[derive(Debug)]
pub(crate) struct ProviderUpdate {
    pub(crate) id: String,
    pub(crate) provider: codex_model_provider::SharedModelProvider,
    pub(crate) catalog: crate::SharedModelsManager,
    pub(crate) configured_catalog: Option<codex_protocol::openai_models::ModelsResponse>,
    pub(crate) client: crate::client::ModelClient,
    pub(crate) inherit_extensions: bool,
}

/// [ag] Recovered tasks must wait for every admission in their tree.
/// Dropping the owner before commit releases the reservations without execution.
#[must_use]
pub struct UpdateBarrier {
    decision: tokio::sync::watch::Sender<bool>,
    pending: tokio_util::task::TaskTracker,
}

impl Default for UpdateBarrier {
    fn default() -> Self {
        Self::new()
    }
}

impl UpdateBarrier {
    pub fn new() -> Self {
        Self {
            decision: tokio::sync::watch::channel(false).0,
            pending: tokio_util::task::TaskTracker::new(),
        }
    }

    pub fn commit(self) {
        self.decision.send_replace(true);
    }

    pub async fn abort(self) {
        drop(self.decision);
        self.pending.close();
        self.pending.wait().await;
    }
}

impl CodexThread {
    // [ag] Apply pending MCP configuration changes before discovery and invocation.
    pub async fn mcp_command_client(&self) -> codex_mcp::McpResourceClient {
        self.session.refresh_mcp_if_dirty().await;
        codex_mcp::McpResourceClient::new(Arc::clone(&self.session.services.mcp_runtime))
    }

    // [ag] Reconnect only the requested registrations.
    pub async fn reconnect_mcp(&self, keys: &[codex_mcp::McpServerKey]) -> anyhow::Result<()> {
        self.session.reconnect_selected_mcp(keys).await
    }

    /// [ag] Take back steers that the model has not read. Returns the removed client IDs.
    pub async fn withdraw_steers(&self, turn_id: &str, client_ids: &[String]) -> Vec<String> {
        self.session
            .input_queue
            .withdraw_user_input(&self.session.active_turn, turn_id, client_ids)
            .await
    }

    /// [ag] Capture the original shell variables for a single in-flight turn.
    pub async fn active_turn_launch_environment(
        &self,
        expected: &str,
    ) -> Option<codex_protocol::launch_environment::EnvironmentSnapshot> {
        let active = self.session.active_turn.lock().await;
        let context = &active.as_ref()?.running()?.turn_context;
        (context.sub_id == expected).then(|| context.launch_environment.clone())
    }

    /// [ag] Recover this turn with its own exports without changing later launches.
    pub async fn recover_turn_for_update(
        &self,
        request: RecoverTurnRequest,
        environment: codex_protocol::launch_environment::EnvironmentSnapshot,
        barrier: &UpdateBarrier,
    ) -> CodexResult<StartIfIdleSubmission> {
        let mut data = codex_extension_api::ExtensionDataInit::new();
        data.insert(crate::session::turn_context::RecoveryEnvironment {
            environment,
            decision: barrier.decision.subscribe(),
            _pending: barrier.pending.token(),
        });
        self.recover_turn_if_idle(WithTurnExtensionData {
            request,
            turn_extension_init: Some(data),
        })
        .await
    }

    /// [ag] Prepare the new client before admitting a single settings update.
    pub async fn update_thread_settings_with_provider(
        &self,
        thread_settings: impl Into<WithTurnExtensionData<ThreadSettingsOverrides>>,
        manager: &crate::ThreadManager,
        config: &crate::config::Config,
        catalog: crate::SharedModelsManager,
    ) -> CodexResult<()> {
        let settings = self.with_provider(thread_settings.into(), manager, config, catalog);
        self.update_thread_settings(settings).await
    }

    fn with_provider(
        &self,
        mut settings: WithTurnExtensionData<ThreadSettingsOverrides>,
        manager: &crate::ThreadManager,
        config: &crate::config::Config,
        catalog: crate::SharedModelsManager,
    ) -> WithTurnExtensionData<ThreadSettingsOverrides> {
        let provider = manager
            .catalog_auth_context(config)
            .model_provider(config.model_provider.clone());
        let update = ProviderUpdate {
            id: config.model_provider_id.clone(),
            client: self.session.services.model_client.for_provider(
                Arc::clone(&provider),
                config,
                self.session.isolation,
                &catalog,
            ),
            provider,
            catalog,
            configured_catalog: config.model_catalog.clone(),
            inherit_extensions: settings.turn_extension_init.is_none(),
        };
        settings
            .turn_extension_init
            .get_or_insert_default()
            .insert(update);
        settings
    }

    /// Apply an operator selection to the specified execution and its chat.
    pub async fn switch_turn_model(
        &self,
        turn_id: &str,
        settings: ThreadSettingsOverrides,
        provider: Option<(
            &crate::ThreadManager,
            &crate::config::Config,
            crate::SharedModelsManager,
        )>,
    ) -> CodexResult<()> {
        let settings = match provider {
            Some((manager, config, catalog)) => {
                self.with_provider(settings.into(), manager, config, catalog)
            }
            None => settings.into(),
        };
        self.session.switch_turn_model(turn_id, settings).await
    }

    // [ag] Stop new launches before closing terminals during a bounded update.
    pub async fn retire_terminals_for_update(&self) {
        let manager = &self.session.services.unified_exec_manager;
        manager.startup_publications.close();
        manager.terminate_all_processes(false).await;
    }

    /// [ag] Export committed Code Mode values without starting an unused host.
    pub async fn code_mode_snapshot_for_update(&self) -> Result<Option<Vec<u8>>, String> {
        let service = &self.session.services.code_mode_service;
        if !service.has_executed() {
            return Ok(None);
        }
        service.session().await?.export_store().await.map(Some)
    }

    /// [ag] A reconnect can rebuild an idle session to apply client overrides.
    pub async fn restored_code_mode_snapshot(&self) -> Result<Option<Vec<u8>>, String> {
        if !self.session.services.code_mode_service.has_restored_store() {
            return Ok(None);
        }
        self.code_mode_snapshot_for_update().await
    }

    /// [ag] Restore committed values before the replacement starts a continuation.
    pub async fn restore_code_mode_for_update(&self, bytes: Vec<u8>) -> Result<(), String> {
        self.session
            .services
            .code_mode_service
            .restore_store(bytes)
            .await
    }

    /// [ag] Apply an operator's selection only to the expected running turn and its thread.
    pub async fn switch_collaboration_mode(
        &self,
        turn_id: &str,
        mode: codex_protocol::config_types::ModeKind,
    ) -> CodexResult<()> {
        self.session
            .switch_collaboration_mode(turn_id, mode, /*agent_step*/ None)
            .await
    }

    // [ag] Read live history for prompt suggestions in temporary side chats.
    /// Capture the current model context for a fork without reading a saved rollout.
    pub async fn live_fork_history(&self) -> Vec<RolloutItem> {
        self.session.guardian_fork_history().await
    }
}
