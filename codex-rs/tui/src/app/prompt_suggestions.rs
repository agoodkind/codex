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
    rename: bool,
    model: Option<String>,
    model_provider: Option<String>,
    usage: crate::token_usage::BackgroundUsage,
) -> Option<String> {
    if model_provider.is_some()
        && matches!(handle, AppServerRequestHandle::Remote(_))
        && !super::provider::rpc::list_providers(handle)
            .await
            .is_ok_and(|page| page.supports_provider_switch)
    {
        tracing::warn!("Update the app server to select a background provider.");
        return None;
    }
    let request_id = RequestId::String(format!("suggestion-sample-{}", request.id));
    let sample = handle.request_typed::<ThreadSampleResponse>(ClientRequest::ThreadSample {
        request_id: request_id.clone(),
        params: ThreadSampleParams {
            thread_id: request.thread_id.to_string(),
            expected_turn_id: turn_id.to_owned(),
            allow_in_progress_turn: rename,
            model_provider,
            model,
            prompt: if rename {
                super::thread_title::rename_prompt()
            } else {
                format!(
                    "{}Return only the suggested message.",
                    crate::prompt_suggestions::PROMPT
                )
            },
            effort: Some(ReasoningEffortConfig::Low),
            thread_source: Some(ThreadSource::Feature(
                if rename {
                    "thread_title"
                } else {
                    "prompt_suggestion"
                }
                .to_owned(),
            )),
            ..Default::default()
        },
    });
    tokio::select! {
        biased;
        _ = request.cancellation.cancelled() => {},
        _ = tokio::time::sleep(SUGGESTION_TIMEOUT) => {},
        result = sample => {
            let response = match result {
                Ok(response) => response,
                Err(error) => {
                    tracing::warn!(%error, rename, "thread/sample failed");
                    return None;
                }
            };
            if let Some(row) = response.model_usage {
                usage.record(if rename { "Titles" } else { "Suggestions" }, row);
            }
            if response.source_turn_id != turn_id {
                return None;
            }
            if rename { return response.text; }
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
            || !self.chat_widget.ready_for_prompt_suggestion()
            || self.has_queued_thread_events()
            || self.thread_unavailable(thread_id)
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
                ServerNotification::ItemCompleted(_)
                    | ServerNotification::TurnCompleted(_)
                    | ServerNotification::ThreadTokenUsageUpdated(_)
                    | ServerNotification::ThreadProviderRateLimitsUpdated(_)
            ) && sender.send(notification.clone()).is_err()
            {
                self.threads.prompt_requests.remove(&key);
            }
            return true;
        }
        self.threads.hidden_prompt_threads.contains(&key)
    }

    // [ag] A rename is independent of automatic prompt suggestions and their cache.
    pub(super) async fn suggest_thread_name(
        &mut self,
        app_server: &mut AppServerSession,
        thread_id: ThreadId,
        request_id: uuid::Uuid,
    ) {
        if self.chat_widget.thread_id() != Some(thread_id) {
            return;
        }
        self.cancel_thread_title_generation(thread_id);
        let turn_id = if let Some(channel) = self.threads.thread_event_channels.get(&thread_id) {
            let store = channel.store.lock().await;
            store
                .active_turn_id()
                .map(str::to_owned)
                .or_else(|| store.latest_turn_id.clone())
        } else {
            None
        };
        if turn_id.is_none() && !self.chat_widget.has_inherited_prompt_context() {
            self.chat_widget.set_generating_title(false);
            self.chat_widget
                .add_error_message("Start a conversation before running /rename.".into());
            self.chat_widget.maybe_send_next_queued_input();
            return;
        }
        let destination = ThreadTitleDestination::RenameSuggestion { request_id };
        let cancellation = tokio_util::sync::CancellationToken::new();
        self.threads
            .pending_thread_titles
            .insert((thread_id, destination), cancellation.clone());
        let request = SuggestionRequest {
            thread_id,
            turn_id,
            id: request_id,
            summary: None,
            generating: Default::default(),
            keys: Default::default(),
            cancellation: cancellation.child_token(),
            generation_finished: Default::default(),
        };
        let events = self.backend_completion_sender(app_server.backend_id());
        Self::start_generation(
            app_server,
            events,
            &self.chat_widget,
            request,
            self.chat_widget.frame_requester(),
            Some(cancellation),
            false,
        );
    }

    pub(super) async fn generate_prompt_suggestion(
        &mut self,
        app_server: &AppServerSession,
        request: SuggestionRequest,
        frame_requester: crate::tui::FrameRequester,
        background_backend: Option<&super::resume_preparation::BackendSettings>,
    ) {
        if request.cancellation.is_cancelled() {
            return;
        }

        // Temporary chats can fork only their current model context.
        let temporary_side = self
            .threads
            .side_threads
            .get(&request.thread_id)
            .is_some_and(|side| side.storage == SideChatStorage::Temporary);
        let backend_id = app_server.backend_id();
        let events = self.backend_completion_sender(backend_id);
        let Some(widget) = self
            .begin_suggestion(backend_id, &request, temporary_side, background_backend)
            .await
        else {
            return;
        };
        request
            .generating
            .store(true, std::sync::atomic::Ordering::Relaxed);
        frame_requester.schedule_frame();
        Self::start_generation(
            app_server,
            events,
            widget,
            request,
            frame_requester,
            None,
            temporary_side,
        );
    }

    fn start_generation(
        app_server: &AppServerSession,
        events: AppEventSender,
        widget: &ChatWidget,
        request: SuggestionRequest,
        frame_requester: crate::tui::FrameRequester,
        title_cancel: Option<tokio_util::sync::CancellationToken>,
        temporary_side: bool,
    ) {
        let handle = app_server.request_handle();
        let backend_id = app_server.backend_id();
        let rename = title_cancel.is_some();
        let settings = &widget.local_settings.tui;
        let model = if rename {
            settings.thread_title_model.clone()
        } else {
            settings.prompt_suggestion_model.clone()
        }
        .or_else(|| {
            settings
                .background_provider
                .as_ref()
                .map(|_| widget.current_model().to_owned())
        });
        let provider = settings.background_provider.clone();
        let usage = widget.background_usage.clone();
        let completion = events.clone();
        let finish = move |request: SuggestionRequest,
                           temporary_thread_id,
                           text: Option<String>| {
            if let Some(cancellation) = title_cancel {
                completion.send(AppEvent::GeneratedThreadTitle {
                    backend_id,
                    cancellation,
                    thread_id: request.thread_id,
                    temporary_thread_id,
                    destination: ThreadTitleDestination::RenameSuggestion { request_id: request.id },
                    result: text.ok_or_else(|| "Could not generate a thread title. Try /rename again or specify a title.".to_owned()),
                });
            } else {
                completion.send(AppEvent::PromptSuggestionFinished {
                    backend_id,
                    request,
                    temporary_thread_id,
                    text,
                });
            }
        };
        if provider.is_some() && matches!(&handle, AppServerRequestHandle::Cloud(_)) {
            tracing::warn!("Configured background providers require a local or remote app server.");
            finish(request, None, None);
            return;
        }
        if !temporary_side && let Some(turn_id) = request.turn_id.clone() {
            tokio::spawn(async move {
                let text =
                    sample_suggestion(&handle, &request, &turn_id, rename, model, provider, usage)
                        .await;
                finish(request, None, text);
            });
            return;
        }

        // [ag] Keep the original workspace and provider for both generation tasks.
        let config = widget.config_ref();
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
            model: Some(model.unwrap_or_else(|| widget.current_model().to_string())),
            service_tier: if provider
                .as_deref()
                .is_some_and(|id| id != config.model_provider_id)
            {
                Some(None)
            } else {
                Some(widget.current_service_tier().map(str::to_owned))
            },
            model_provider: Some(provider.unwrap_or_else(|| config.model_provider_id.clone())),
            cwd: Some(cwd.clone()),
            runtime_workspace_roots: Some(Vec::new()),
            permissions: Some(BUILT_IN_PERMISSION_PROFILE_READ_ONLY.to_string()),
            approval_policy: Some(AskForApproval::Never),
            ephemeral: true,
            exclude_turns: true,
            thread_source: Some(ThreadSource::Feature("prompt_suggestion".to_string())),
            ..Default::default()
        };
        // [ag] Temporary suggestions use a separate turn instead of thread/sample.
        let low_supported = params.model_provider.as_ref().is_some_and(|id| {
            let provider = if id == &config.model_provider_id {
                Some(&config.model_provider)
            } else {
                config.model_providers.get(id)
            };
            provider.is_some_and(|info| !info.is_openai())
                && widget
                    .model_catalog()
                    .models_for(&params.model_provider)
                    .iter()
                    .any(|preset| {
                        Some(&preset.model) == params.model.as_ref()
                            && preset
                                .supported_reasoning_efforts
                                .iter()
                                .any(|level| level.effort == ReasoningEffortConfig::Low)
                    })
        });
        let effort = if rename || low_supported {
            Some(ReasoningEffortConfig::Low)
        } else {
            widget.current_reasoning_effort()
        };
        let cancellation = request.cancellation.clone();
        let finished = request.generation_finished.clone();
        let failure = rename.then(|| (finish.clone(), request.clone()));
        tokio::spawn(async move {
            tokio::select! {
                _ = cancellation.cancelled() => {},
                _ = finished.cancelled() => return,
                _ = tokio::time::sleep(SUGGESTION_TIMEOUT) => cancellation.cancel(),
            }
            if let Some((finish, request)) = failure {
                finish(request, None, None);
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
            let fork = match fork {
                Ok(fork) => fork,
                Err(error) => {
                    tracing::warn!(%error, rename, "could not start generation fork");
                    request.cancellation.cancel();
                    return;
                }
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
                let (prompt, schema) = if rename {
                    (
                        super::thread_title::rename_prompt(),
                        super::thread_title::thread_title_output_schema(),
                    )
                } else {
                    let prompt = format!(
                        "{}Return the message in the suggestion field.",
                        crate::prompt_suggestions::PROMPT
                    );
                    let schema = json!({
                        "type": "object",
                        "properties": {"suggestion": {"type": "string", "minLength": 1, "maxLength": 240}},
                        "required": ["suggestion"],
                        "additionalProperties": false,
                    });
                    (prompt, schema)
                };
                let mut turn = TemporaryThreadKind::PromptSuggestion
                    .turn_params(thread, prompt, schema, effort);
                turn.environments = Some(Vec::new());
                turn.summary = request.summary;
                let result = run_temporary_structured_turn(
                    handle,
                    turn,
                    receiver,
                    request.cancellation.clone(),
                    Some((usage, if rename { "Titles" } else { "Suggestions" })),
                )
                .await;
                request.generation_finished.cancel();
                if let Err(error) = &result
                    && !request.cancellation.is_cancelled()
                {
                    tracing::warn!(%error, rename, "generation fork failed");
                }
                if rename {
                    result.ok()
                } else {
                    result
                        .ok()
                        .and_then(|text| crate::prompt_suggestions::parse_suggestion(&text))
                }
            };
            finish(request, Some(temporary_thread_id), text);
        });
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
