//! [ag] Fork additions to `app_server_session`.

use super::*;

/// Fork state for one server connection.
#[derive(Default)]
pub(crate) struct SessionForkState {
    pub(super) startup: super::tui_bootstrap::Startup,
    // Only the submitting terminal can identify its own environment.
    pub(crate) hook_context: Option<HashMap<String, String>>,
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
    pub(crate) fn with_local_config(mut self, config: &Config) -> Self {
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
