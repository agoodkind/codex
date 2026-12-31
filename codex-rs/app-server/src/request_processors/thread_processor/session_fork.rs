//! [ag] Read the source of a side chat fork while retaining the caller's subscription.

use super::*;
use codex_session_fork_policy::source::Intent;
use codex_session_fork_policy::source::ParentModel;
use codex_session_fork_policy::source::Request;
use codex_session_fork_policy::source::Source;

pub(super) struct LiveFork {
    pub(super) id: ThreadId,
    pub(super) parent: Arc<CodexThread>,
    pub(super) history: Vec<RolloutItem>,
    pub(super) cwd: Option<PathBuf>,
}

pub(super) fn request(params: &ThreadForkParams) -> Request {
    use codex_app_server_protocol::ThreadSource::Feature;
    let intent = match &params.thread_source {
        Some(Feature(name))
            if name == codex_protocol::protocol::ThreadSource::TUI_SIDE_CHAT_FORK =>
        {
            Intent::PromoteSideChat
        }
        Some(Feature(name)) if name == "prompt_suggestion" => Intent::SuggestPrompt,
        _ => Intent::Other,
    };
    Request {
        intent,
        ephemeral: params.ephemeral,
        attached: params.attach_to_source,
        exclude_turns: params.exclude_turns,
        has_path_or_cutoff: params.path.is_some()
            || params.last_turn_id.is_some()
            || params.before_turn_id.is_some(),
        defer_goal: params.defer_goal_continuation,
    }
}

impl ThreadRequestProcessor {
    pub(super) async fn live_fork(
        &self,
        source: Source,
        request_id: &ConnectionRequestId,
        thread_id: &str,
    ) -> Result<Option<LiveFork>, JSONRPCErrorError> {
        if source == Source::SideChat {
            let id = ThreadId::from_string(thread_id)
                .map_err(|_| invalid_request("Invalid side chat ID."))?;
            if !self
                .thread_state_manager
                .subscribed_connection_ids(id)
                .await
                .contains(&request_id.connection_id)
            {
                return Err(invalid_request("Open the side chat before forking it."));
            }
            let parent = self
                .thread_manager
                .get_thread(id)
                .await
                .map_err(|_| invalid_request("Reopen the side chat before forking it."))?;
            let snapshot = parent.config_snapshot().await;
            if snapshot
                .thread_source
                .as_ref()
                .map(codex_protocol::protocol::ThreadSource::as_str)
                != Some(codex_protocol::protocol::ThreadSource::TUI_SIDE_CHAT)
            {
                return Err(invalid_request("Select a side chat to fork."));
            }
            let cwd = Some(snapshot.cwd().to_path_buf());
            let history = Box::pin(parent.side_chat_fork_history(self.thread_store.as_ref()))
                .await
                .map_err(thread_store_resume_read_error)?;
            return Ok(Some(LiveFork {
                id,
                parent,
                history,
                cwd,
            }));
        }
        if source == Source::TryTemporaryChat
            && let Ok(id) = ThreadId::from_string(thread_id)
            && let Ok(parent) = self.thread_manager.get_thread(id).await
            && parent.config_snapshot().await.ephemeral
        {
            if !self
                .thread_state_manager
                .subscribed_connection_ids(id)
                .await
                .contains(&request_id.connection_id)
            {
                return Err(invalid_request(
                    "Subscribe to the side chat before requesting a suggestion",
                ));
            }
            if parent.has_active_turn().await {
                return Err(invalid_request("Wait for the side chat to finish its turn"));
            }
            let history = parent.live_fork_history().await;
            return Ok(Some(LiveFork {
                id,
                parent,
                history,
                cwd: None,
            }));
        }
        Ok(None)
    }
}

pub(super) async fn parent_model(
    parent: Option<&CodexThread>,
    stored: Option<&StoredThread>,
) -> Option<ParentModel> {
    if let Some(parent) = parent {
        let snapshot = parent.config_snapshot().await;
        return Some(ParentModel {
            provider: snapshot.model_provider_id,
            model: Some(snapshot.model),
        });
    }
    stored.map(|source| ParentModel {
        provider: source.model_provider.clone(),
        model: source.model.clone(),
    })
}
