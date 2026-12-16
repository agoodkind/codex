// [ag] Suggest the next prompt after the conversation becomes idle.
//! Sample a saved turn or fork inherited context when the server cannot sample it.

use super::app_server_event_targets::ServerNotificationThreadTarget;
use super::app_server_event_targets::server_notification_thread_target;
use super::*;
use crate::app_server_session::SideChatStorage;
use crate::prompt_suggestions::SuggestionRequest;
use crate::temporary_structured_request::TemporaryThreadKind;
use crate::temporary_structured_request::isolated_thread_config;
use crate::temporary_structured_request::run_temporary_structured_turn;
use crate::temporary_structured_request::unsubscribe_temporary_thread;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::AskForApproval;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::SandboxPolicy;
use codex_app_server_protocol::ThreadForkParams;
use codex_app_server_protocol::ThreadForkResponse;
use codex_app_server_protocol::ThreadSampleCancelParams;
use codex_app_server_protocol::ThreadSampleCancelResponse;
use codex_app_server_protocol::ThreadSampleParams;
use codex_app_server_protocol::ThreadSampleResponse;
use codex_app_server_protocol::ThreadSource;
use codex_protocol::models::BUILT_IN_PERMISSION_PROFILE_READ_ONLY;
use serde_json::json;

mod cache;
pub(super) use cache::TurnSuggestion;

const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(30);

// [ag] The server preserves the source prompt and intercepts tool calls before execution.
async fn sample_suggestion(
    handle: &AppServerRequestHandle,
    request: &SuggestionRequest,
    turn_id: &str,
) -> Option<String> {
    let request_id = RequestId::String(format!("suggestion-sample-{}", request.id));
    let sample = handle.request_typed::<ThreadSampleResponse>(ClientRequest::ThreadSample {
        request_id: request_id.clone(),
        params: ThreadSampleParams {
            thread_id: request.thread_id.to_string(),
            expected_turn_id: turn_id.to_owned(),
            prompt: format!(
                "{}Return only the suggested message.",
                crate::prompt_suggestions::PROMPT
            ),
            effort: Some(ReasoningEffortConfig::Low),
            thread_source: Some(ThreadSource::Feature("prompt_suggestion".to_owned())),
            ..Default::default()
        },
    });
    tokio::select! {
        biased;
        _ = request.cancellation.cancelled() => {},
        _ = tokio::time::sleep(SUGGESTION_TIMEOUT) => {},
        result = sample => {
            let Ok(response) = result else {
                tracing::debug!("prompt suggestion sample failed");
                return None;
            };
            if response.source_turn_id != turn_id {
                return None;
            }
            return crate::prompt_suggestions::validate_suggestion(response.text.as_deref()?);
        }
    }
    request.cancellation.cancel();
    let handle = handle.clone();
    let id = request.id;
    tokio::spawn(async move {
        let cancel =
            handle.request_typed::<ThreadSampleCancelResponse>(ClientRequest::ThreadSampleCancel {
                request_id: RequestId::String(format!("suggestion-cancel-{id}")),
                params: ThreadSampleCancelParams { request_id },
            });
        if !matches!(
            tokio::time::timeout(SUGGESTION_TIMEOUT, cancel).await,
            Ok(Ok(_))
        ) {
            tracing::debug!("could not cancel prompt suggestion sample");
        }
    });
    None
}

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
        let turn_id = store.latest_turn_id.clone();
        drop(store);
        if let Some(request) = self
            .threads
            .suggestions
            .get(&self.thread_view_key(thread_id))
            .and_then(|saved| saved.pending_for(turn_id.as_deref()))
        {
            self.chat_widget.attach_prompt_suggestion(request);
            return;
        }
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
        // A new turn supersedes a pending suggestion even when another chat has focus.
        if matches!(notification, ServerNotification::TurnStarted(_)) {
            self.threads.suggestions.remove(&key);
        }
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

    pub(super) async fn generate_prompt_suggestion(
        &mut self,
        app_server: &AppServerSession,
        request: SuggestionRequest,
        frame_requester: crate::tui::FrameRequester,
    ) {
        if !self.local_settings.tui.prompt_suggestions_enabled()
            || request.cancellation.is_cancelled()
            || self.chat_widget.thread_id() != Some(request.thread_id)
        {
            request.cancellation.cancel();
            return;
        }

        // Temporary chats can fork only their current model context.
        let temporary_side = self
            .threads
            .side_threads
            .get(&request.thread_id)
            .is_some_and(|side| side.storage == SideChatStorage::Temporary);
        let handle = app_server.request_handle();
        let backend_id = app_server.backend_id();
        if !self
            .begin_suggestion(backend_id, &request, temporary_side)
            .await
        {
            return;
        }
        request
            .generating
            .store(true, std::sync::atomic::Ordering::Relaxed);
        frame_requester.schedule_frame();
        let events = self.backend_completion_sender(backend_id);
        if !temporary_side && let Some(turn_id) = request.turn_id.clone() {
            tokio::spawn(async move {
                let text = sample_suggestion(&handle, &request, &turn_id).await;
                events.send(AppEvent::PromptSuggestionFinished {
                    backend_id,
                    request,
                    temporary_thread_id: None,
                    text,
                });
            });
            return;
        }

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
            thread_id: request.thread_id.to_string(),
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
                _ = finished.cancelled() => return,
                _ = tokio::time::sleep(SUGGESTION_TIMEOUT) => cancellation.cancel(),
            }
            // Restore the placeholder even if a late fork still needs cleanup.
            frame_requester.schedule_frame();
        });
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
            config.insert(
                "features.send_message_to_user_async".to_string(),
                false.into(),
            );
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
                let mut turn = TemporaryThreadKind::PromptSuggestion.turn_params(
                    thread,
                    format!("{}Return the message in the suggestion field.", crate::prompt_suggestions::PROMPT),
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
                temporary_thread_id: Some(temporary_thread_id),
                text,
            });
        });
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
