//! Generate an editable follow-up for the active conversation in an isolated fork.

use super::app_server_event_targets::ServerNotificationThreadTarget;
use super::app_server_event_targets::server_notification_thread_target;
use super::*;
use crate::app_server_session::SideChatStorage;
use crate::prompt_suggestions::SuggestionRequest;
use crate::temporary_structured_request::TemporaryThreadKind;
use crate::temporary_structured_request::isolated_thread_config;
use crate::temporary_structured_request::run_temporary_structured_turn;
use crate::temporary_structured_request::unsubscribe_temporary_thread;
use codex_app_server_protocol::AskForApproval;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::SandboxPolicy;
use codex_app_server_protocol::ThreadForkParams;
use codex_app_server_protocol::ThreadForkResponse;
use codex_app_server_protocol::ThreadSource;
use codex_protocol::models::BUILT_IN_PERMISSION_PROFILE_READ_ONLY;
use serde_json::json;

const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(30);

impl App {
    pub(super) async fn suggest_when_idle(&mut self, thread_id: ThreadId) {
        if self.chat_widget.thread_id() != Some(thread_id)
            || self.has_queued_thread_events()
            || !self.chat_widget.ready_for_prompt_suggestion()
        {
            return;
        }
        let Some(channel) = self.threads.thread_event_channels.get(&thread_id) else {
            return;
        };
        let store = channel.store.lock().await;
        if store.active_turn_id().is_some() {
            return;
        }
        let Some(turn_id) = store.latest_turn_id.clone() else {
            return;
        };
        drop(store);
        self.chat_widget.suggest_next_prompt(turn_id);
    }

    /// Keep ephemeral notifications out of the persistent conversation registry.
    pub(super) fn route_prompt_notification(
        &mut self,
        backend: crate::backend_id::BackendId,
        notification: &ServerNotification,
    ) -> bool {
        let ServerNotificationThreadTarget::Thread(id) =
            server_notification_thread_target(notification)
        else {
            return false;
        };
        let key = backend.thread(id);
        if let ServerNotification::ThreadStarted(started) = notification
            && started.thread.ephemeral
            && matches!(started.thread.thread_source.as_ref(),
                Some(ThreadSource::Feature(feature)) if feature == "prompt_suggestion")
        {
            self.threads.hidden_prompt_threads.push_back(key);
            if self.threads.hidden_prompt_threads.len() > 32 {
                self.threads.hidden_prompt_threads.pop_front();
            }
            return true;
        }
        if let Some(sender) = self.threads.prompt_requests.get(&key) {
            if matches!(
                notification,
                ServerNotification::ItemCompleted(_) | ServerNotification::TurnCompleted(_)
            ) && sender.send(notification.clone()).is_err()
            {
                self.threads.prompt_requests.remove(&key);
            }
            return true;
        }
        self.threads.hidden_prompt_threads.contains(&key)
    }

    pub(super) fn generate_prompt_suggestion(
        &mut self,
        app_server: &AppServerSession,
        request: SuggestionRequest,
    ) {
        if !self.local_settings.tui.prompt_suggestions_enabled()
            || request.cancellation.is_cancelled()
            || self.chat_widget.thread_id() != Some(request.thread_id)
            || !self.chat_widget.composer_is_empty()
        {
            request.cancellation.cancel();
            return;
        }

        // Temporary side chats do not save the history that thread/fork requires.
        let side = self
            .threads
            .side_threads
            .get(&request.thread_id)
            .filter(|side| side.storage == SideChatStorage::Temporary);
        let side_history = side.map(|_| super::recap::recap_history(&self.transcript_cells));
        let config = self.chat_widget.config_ref();
        let cwd = if app_server.uses_remote_workspace() {
            app_server
                .remote_cwd_override()
                .map(|cwd| cwd.to_string_lossy().into_owned())
                .unwrap_or_else(|| config.cwd.display().to_string())
        } else {
            config.cwd.display().to_string()
        };
        let mut params = ThreadForkParams {
            thread_id: side
                .map_or(request.thread_id, |side| side.parent_thread_id)
                .to_string(),
            last_turn_id: side.is_none().then(|| request.turn_id.clone()),
            model: Some(self.chat_widget.current_model().to_string()),
            model_provider: Some(config.model_provider_id.clone()),
            service_tier: Some(self.chat_widget.current_service_tier().map(str::to_owned)),
            cwd: Some(cwd.clone()),
            runtime_workspace_roots: Some(Vec::new()),
            permissions: Some(BUILT_IN_PERMISSION_PROFILE_READ_ONLY.to_string()),
            approval_policy: Some(AskForApproval::Never),
            ephemeral: true,
            exclude_turns: true,
            thread_source: Some(ThreadSource::Feature("prompt_suggestion".to_string())),
            ..Default::default()
        };
        let effort = self.chat_widget.current_reasoning_effort();
        let cancellation = request.cancellation.clone();
        let finished = request.generation_finished.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = cancellation.cancelled() => {},
                _ = finished.cancelled() => {},
                _ = tokio::time::sleep(SUGGESTION_TIMEOUT) => cancellation.cancel(),
            }
        });

        let handle = app_server.request_handle();
        let backend_id = app_server.backend_id();
        let events = self.backend_completion_sender(backend_id);
        tokio::spawn(async move {
            let config = tokio::select! {
                _ = request.cancellation.cancelled() => return,
                config = isolated_thread_config(&handle, cwd) => config,
            };
            let Ok(mut config) = config else {
                tracing::debug!("could not read prompt suggestion isolation settings");
                request.cancellation.cancel();
                return;
            };
            // Fork history can select a multi-agent version independently of feature flags.
            config.insert("agents.enabled".to_string(), false.into());
            config.insert("features.sleep_tool".to_string(), false.into());
            config.insert("features.send_message_to_user_async".to_string(), false.into());
            params.config = Some(config);
            // Wait for the fork ID even after cancellation to detach late responses.
            let fork = handle
                .request_typed::<ThreadForkResponse>(ClientRequest::ThreadFork {
                    request_id: RequestId::String(format!("suggestion-fork-{}", request.id)),
                    params,
                })
                .await;
            let Ok(fork) = fork else {
                tracing::debug!("could not start prompt suggestion fork");
                request.cancellation.cancel();
                return;
            };
            let thread = fork.thread.id;
            let Ok(temporary_thread_id) = ThreadId::from_string(&thread) else {
                request.cancellation.cancel();
                unsubscribe_temporary_thread(&handle, thread).await;
                return;
            };
            if request.cancellation.is_cancelled()
                || !fork.thread.ephemeral
                || fork.approval_policy != AskForApproval::Never
                || !matches!(fork.sandbox, SandboxPolicy::ReadOnly { .. })
            {
                request.cancellation.cancel();
                unsubscribe_temporary_thread(&handle, thread).await;
                return;
            }

            let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
            let (registered, ready) = tokio::sync::oneshot::channel();
            events.send(AppEvent::PromptSuggestionStarted {
                backend_id,
                temporary_thread_id,
                sender,
                registered,
                request: request.clone(),
            });
            let registered = tokio::select! {
                _ = request.cancellation.cancelled() => false,
                result = ready => result.is_ok(),
            };
            let text = if !registered {
                request.cancellation.cancel();
                unsubscribe_temporary_thread(&handle, thread).await;
                None
            } else {
                let mut prompt = crate::prompt_suggestions::PROMPT.to_owned();
                if let Some(history) = side_history {
                    prompt.push_str("\nUse the main chat as background. Suggest the next message in this side chat.\n");
                    prompt.push_str(&history);
                }
                let mut turn = TemporaryThreadKind::PromptSuggestion.turn_params(
                    thread,
                    prompt,
                    json!({
                        "type": "object",
                        "properties": {"suggestion": {"type": "string", "minLength": 1, "maxLength": 240}},
                        "required": ["suggestion"],
                        "additionalProperties": false,
                    }),
                    effort,
                );
                turn.environments = Some(Vec::new());
                turn.summary = request.summary;
                let result = run_temporary_structured_turn(
                    handle,
                    turn,
                    receiver,
                    request.cancellation.clone(),
                )
                .await;
                request.generation_finished.cancel();
                result
                    .ok()
                    .and_then(|text| crate::prompt_suggestions::parse_suggestion(&text))
            };
            events.send(AppEvent::PromptSuggestionFinished {
                backend_id,
                request,
                temporary_thread_id,
                text,
            });
        });
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
