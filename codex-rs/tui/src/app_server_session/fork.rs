//! [ag] Fork additions to `app_server_session`.

use super::*;
use crate::startup_draft::workspace_retry::WorkspaceCheck;

/// Fork state for one server connection.
#[derive(Default)]
pub(crate) struct SessionForkState {
    pub(crate) workspace_check: Option<tokio::sync::watch::Receiver<WorkspaceCheck>>,
    // The daemon checks whether this exact turn still needs a continuation.
    pub(crate) recovery_turns: HashMap<ThreadId, String>,
    // Only the submitting terminal can identify its own environment.
    pub(crate) hook_context: Option<HashMap<String, String>>,
    pub(crate) agent_reactions: bool,
    // Request-only views need the same server assignment as their owner.
    pub(crate) request_status: crate::app_event_sender::RequestStatus,
    // The daemon may exit before the locked view finishes reading history.
    pub(crate) update_preview: Option<Box<Thread>>,
}

// [ag] Only an explicit refusal of thread/resume can defer the initial attachment.
pub(crate) fn resume_blocked_by_update(error: &TypedRequestError) -> bool {
    matches!(
        error,
        TypedRequestError::Server { method, source }
            if method == "thread/resume" && source.code == JSONRPC_INVALID_REQUEST
                && (is_server_shutting_down_error(source)
                    || source.data.as_ref().is_some_and(|data| data["reason"] == "serverUpdating"))
    )
}

impl AppServerSession {
    pub(super) fn reaction_metadata(&self) -> Option<HashMap<String, String>> {
        self.fork.agent_reactions.then(|| {
            HashMap::from([(
                codex_protocol::reaction::METADATA_KEY.into(),
                true.to_string(),
            )])
        })
    }

    pub(crate) fn with_local_config(mut self, config: &Config) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if self.thread_params_mode() == ThreadParamsMode::Embedded
            && !self.uses_embedded_app_server()
        {
            self.fork.recovery_turns =
                crate::cli_restart::restart_turns(config.codex_home.as_path());
        }
        if !self.uses_remote_workspace() {
            let user = config.config_layer_stack.effective_user_config();
            let keys = user
                .as_ref()
                .and_then(|user| user.get("tui"))
                .and_then(|tui| tui.get("prompt_hooks"))
                .and_then(|hooks| hooks.get("share_env"))
                .and_then(|keys| keys.as_array());
            self.refresh_hook_context(keys.into_iter().flatten().filter_map(|key| key.as_str()));
        }
        self.with_local_codex_home(&config.codex_home)
    }

    pub(super) fn request_turn_recovery(&self, id: ThreadId, params: &mut ThreadResumeParams) {
        if self.thread_params_mode() == ThreadParamsMode::Embedded
            && !self.uses_embedded_app_server()
            && let Some(previous) = self.fork.recovery_turns.get(&id)
        {
            params.config.get_or_insert_default().insert(
                "__codex_recover_turn".into(),
                serde_json::Value::String(previous.clone()),
            );
        }
    }

    pub(super) fn verify_turn_recovery(
        &mut self,
        id: ThreadId,
        turns: &[codex_app_server_protocol::Turn],
    ) {
        let Some(previous) = self.fork.recovery_turns.remove(&id) else {
            return;
        };
        // Keep the server's interruption notice if cancellation won the race.
        let Some(latest) = turns.last() else {
            tracing::warn!(%id, %previous, "The daemon did not return history for a working chat");
            return;
        };
        let resumed = latest.id == previous
            || turns.windows(2).any(|pair| {
                pair[0].id == previous
                    && crate::history_cell::InterruptionNotice::is_update(&pair[0])
                    && pair[1].id == latest.id
            });
        let confirmed = resumed
            && matches!(
                latest.status,
                codex_app_server_protocol::TurnStatus::InProgress
                    | codex_app_server_protocol::TurnStatus::Completed
            );
        tracing::info!(%id, %previous, latest = %latest.id, status = ?latest.status, confirmed, "Checked the working chat after reconnect");
    }

    pub(crate) fn refresh_hook_context<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        if self.uses_remote_workspace() {
            return;
        }
        let values: HashMap<_, _> = names
            .filter_map(|key| std::env::var(key).ok().map(|value| (key.to_owned(), value)))
            .collect();
        self.fork.hook_context = (!values.is_empty()).then_some(values);
    }

    /// Take back steers that the model has not read. Returns the removed client IDs.
    pub(crate) async fn withdraw_steers(
        &mut self,
        thread_id: ThreadId,
        turn_id: String,
        client_ids: &[String],
    ) -> Result<Vec<String>> {
        let request_id = self.next_request_id();
        let response: codex_app_server_protocol::TurnSteerWithdrawResponse = self
            .request_handle
            .request_typed(ClientRequest::TurnSteerWithdraw {
                request_id,
                params: codex_app_server_protocol::TurnSteerWithdrawParams {
                    thread_id: thread_id.to_string(),
                    turn_id,
                    client_user_message_ids: client_ids.to_vec(),
                },
            })
            .await?;
        Ok(response.withdrawn)
    }

    pub(crate) async fn switch_turn_model(
        &mut self,
        turn_id: String,
        settings: codex_app_server_protocol::TurnModelSwitchSettings,
    ) -> Result<()> {
        let request_id = self.next_request_id();
        let _: codex_app_server_protocol::TurnModelSwitchResponse = self
            .request_handle
            .request_typed(ClientRequest::TurnModelSwitch {
                request_id,
                params: codex_app_server_protocol::TurnModelSwitchParams { turn_id, settings },
            })
            .await?;
        Ok(())
    }

    pub(crate) async fn switch_turn_mode(
        &mut self,
        thread_id: ThreadId,
        turn_id: String,
        mode: codex_protocol::config_types::ModeKind,
    ) -> Result<()> {
        let request_id = self.next_request_id();
        let _: codex_app_server_protocol::TurnModeSwitchResponse = self
            .request_handle
            .request_typed(ClientRequest::TurnModeSwitch {
                request_id,
                params: codex_app_server_protocol::TurnModeSwitchParams {
                    thread_id: thread_id.to_string(),
                    turn_id,
                    mode,
                },
            })
            .await?;
        Ok(())
    }
}
