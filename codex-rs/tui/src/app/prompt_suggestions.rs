// [ag] Suggest the next prompt after the conversation becomes idle.
//! Sample a saved turn or fork inherited context when the server cannot sample it.

use super::app_server_event_targets::ServerNotificationThreadTarget;
use super::app_server_event_targets::server_notification_thread_target;
use super::*;
use crate::app_server_session::SideChatStorage;
use crate::prompt_suggestions::SuggestionRequest;
use crate::temporary_structured_request::TemporaryStructuredThreadOptions;
use crate::temporary_structured_request::TemporaryThreadKind;
use crate::temporary_structured_request::isolated_thread_config;
use crate::temporary_structured_request::run_temporary_structured_turn;
use crate::temporary_structured_request::start_temporary_thread;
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

pub(super) mod cache;
pub(super) use cache::TurnSuggestion;

const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) enum Sample<'a> {
    Suggestion,
    Rename(String),
    Review(&'a str),
}

impl Sample<'_> {
    pub(super) fn model(&self, widget: &ChatWidget) -> Option<String> {
        let settings = &widget.local_settings.tui;
        match self {
            Self::Suggestion => settings.suggestion_model().map(str::to_owned),
            Self::Rename(_) | Self::Review(_) => settings.title_model().map(str::to_owned),
        }
        .or_else(|| {
            settings
                .background
                .provider
                .as_ref()
                .map(|_| widget.current_model().to_owned())
        })
    }
}

impl SuggestionRequest {
    pub(super) fn for_title(
        thread_id: ThreadId,
        turn_id: Option<String>,
        id: uuid::Uuid,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> Self {
        Self {
            thread_id,
            turn_id,
            id,
            cancellation: cancellation.child_token(),
            manual: false,
            guidance: None,
            empty_history: false,
            summary: None,
            generating: Default::default(),
            keys: Default::default(),
        }
    }
}

// [ag] The server preserves the source prompt and intercepts tool calls before execution.
pub(super) async fn sample_suggestion(
    handle: &AppServerRequestHandle,
    request: &SuggestionRequest,
    turn_id: &str,
    kind: Sample<'_>,
    model: Option<String>,
    model_provider: Option<String>,
    usage: crate::token_usage::BackgroundUsage,
) -> Option<String> {
    let rename = !matches!(kind, Sample::Suggestion);
    let deadline = tokio::time::Instant::now() + SUGGESTION_TIMEOUT;
    if model_provider.is_some() && matches!(handle, AppServerRequestHandle::Remote(_)) {
        let providers = tokio::select! {
            _ = request.cancellation.cancelled() => return None,
            _ = tokio::time::sleep_until(deadline) => return None,
            page = super::provider::rpc::list_providers(handle) => page,
        };
        if !providers.is_ok_and(|page| page.supports_provider_switch) {
            tracing::warn!("Update the app server to select a background provider.");
            return None;
        }
    }
    let request_id = RequestId::String(format!("suggestion-sample-{}", request.id));
    let sample = handle.request_typed::<ThreadSampleResponse>(ClientRequest::ThreadSample {
        request_id: request_id.clone(),
        params: ThreadSampleParams {
            thread_id: request.thread_id.to_string(),
            expected_turn_id: turn_id.to_owned(),
            allow_in_progress_turn: matches!(kind, Sample::Rename(_)) || request.manual,
            output_schema: rename.then(super::thread_title::thread_title_output_schema),
            model_provider,
            model,
            prompt: match kind {
                Sample::Rename(prompt) => prompt,
                Sample::Review(title) => super::thread_title::review_prompt(title),
                Sample::Suggestion => request.prompt("Return only the suggested message."),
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
        _ = tokio::time::sleep_until(deadline) => {},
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

// [ag] A blank chat has no history to fork.
async fn start_prompt_thread(
    handle: &AppServerRequestHandle,
    request: &SuggestionRequest,
    options: TemporaryStructuredThreadOptions,
    service_tier: Option<String>,
    cancellation: &tokio_util::sync::CancellationToken,
) -> color_eyre::Result<ThreadId> {
    let (thread, approval, sandbox) = if request.empty_history {
        let response = start_temporary_thread(handle, options).await?;
        (response.thread, response.approval_policy, response.sandbox)
    } else {
        let config = tokio::select! {
            _ = cancellation.cancelled() => return Err(color_eyre::eyre::eyre!("suggestion canceled")),
            config = isolated_thread_config(handle, options.cwd.clone(), options.kind) => config?,
        };
        let fork = handle
            .request_typed::<ThreadForkResponse>(ClientRequest::ThreadFork {
                request_id: RequestId::String(format!("suggestion-fork-{}", request.id)),
                params: ThreadForkParams {
                    thread_id: request.thread_id.to_string(),
                    model: Some(options.model),
                    service_tier: Some(service_tier),
                    model_provider: Some(options.model_provider),
                    cwd: Some(options.cwd),
                    runtime_workspace_roots: Some(Vec::new()),
                    permissions: Some(BUILT_IN_PERMISSION_PROFILE_READ_ONLY.to_string()),
                    approval_policy: Some(AskForApproval::Never),
                    ephemeral: true,
                    exclude_turns: true,
                    thread_source: Some(ThreadSource::Feature("prompt_suggestion".to_string())),
                    config: Some(config),
                    ..Default::default()
                },
            })
            .await?;
        (fork.thread, fork.approval_policy, fork.sandbox)
    };
    if thread.ephemeral
        && approval == AskForApproval::Never
        && matches!(sandbox, SandboxPolicy::ReadOnly { .. })
        && let Ok(id) = ThreadId::from_string(&thread.id)
    {
        return Ok(id);
    }
    unsubscribe_temporary_thread(handle, thread.id).await;
    Err(color_eyre::eyre::eyre!(
        "expected a temporary read-only suggestion thread"
    ))
}

impl App {
    pub(super) async fn suggest_when_idle(&mut self, thread_id: ThreadId) {
        if self.chat_widget.thread_id() != Some(thread_id)
            || self.chat_widget.has_prompt_suggestion()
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
        let status = store.latest_turn_status.clone();
        drop(store);
        let pending = self
            .threads
            .fork
            .suggestions
            .get(&self.thread_view_key(thread_id))
            .and_then(|saved| saved.pending_for(turn_id.as_deref()));
        self.chat_widget
            .reconcile_prompt_suggestion(turn_id, status, pending);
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
            self.threads.fork.suggestions.remove(&key);
            self.cancel_title_review(id);
        }
        if let ServerNotification::ThreadStarted(started) = notification
            && started.thread.ephemeral
            && matches!(started.thread.thread_source.as_ref(),
                Some(ThreadSource::Feature(feature)) if feature == "prompt_suggestion")
        {
            self.threads.fork.hidden_prompt_threads.push_back(key);
            if self.threads.fork.hidden_prompt_threads.len() > 32 {
                self.threads.fork.hidden_prompt_threads.pop_front();
            }
            return true;
        }
        if let Some(sender) = self.threads.fork.prompt_requests.get(&key) {
            if matches!(
                notification,
                ServerNotification::ItemCompleted(_)
                    | ServerNotification::TurnCompleted(_)
                    | ServerNotification::ThreadTokenUsageUpdated(_)
                    | ServerNotification::ThreadProviderRateLimitsUpdated(_)
            ) && sender.send(notification.clone()).is_err()
            {
                self.threads.fork.prompt_requests.remove(&key);
            }
            return true;
        }
        self.threads.fork.hidden_prompt_threads.contains(&key)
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
        if !self.chat_widget.background_model_available() {
            self.chat_widget.set_generating_title(false);
            if self.chat_widget.workspace_pending() {
                self.chat_widget.report_pending_workspace("rename");
                return;
            }
            self.chat_widget
                .add_error_message("Choose an available provider before running /rename.".into());
            return;
        }
        self.cancel_thread_title_generation(thread_id);
        let turn_id = if let Some(channel) = self.threads.thread_event_channels.get(&thread_id) {
            // A resumed snapshot can include an older unfinished turn. Sampling requires
            // the newest turn, including when that turn is still in progress.
            channel.store.lock().await.latest_turn_id.clone()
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
        let request = SuggestionRequest::for_title(thread_id, turn_id, request_id, &cancellation);
        let events = self.backend_completion_sender(app_server.backend_id());
        Self::start_generation(
            app_server,
            events,
            &self.chat_widget,
            request,
            Some(cancellation),
            false,
        );
    }

    pub(super) async fn generate_prompt_suggestion(
        &mut self,
        app_server: &AppServerSession,
        mut request: SuggestionRequest,
        frame_requester: crate::tui::FrameRequester,
        background_backend: Option<&super::resume_preparation::BackendSettings>,
    ) {
        if request.cancellation.is_cancelled() {
            return;
        }
        if request.manual
            && let Some(channel) = self.threads.thread_event_channels.get(&request.thread_id)
        {
            let store = channel.store.lock().await;
            request.turn_id = store
                .active_turn_id()
                .map(str::to_owned)
                .or_else(|| store.latest_turn_id.clone());
            request.empty_history &= request.turn_id.is_none();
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
        Self::start_generation(app_server, events, widget, request, None, temporary_side);
    }

    fn start_generation(
        app_server: &AppServerSession,
        events: AppEventSender,
        widget: &ChatWidget,
        request: SuggestionRequest,
        title_cancel: Option<tokio_util::sync::CancellationToken>,
        temporary_side: bool,
    ) {
        let handle = app_server.request_handle();
        let backend_id = app_server.backend_id();
        let rename = title_cancel.is_some();
        let kind = if rename {
            Sample::Rename(super::thread_title::rename_prompt(
                widget.thread_name().as_deref(),
            ))
        } else {
            Sample::Suggestion
        };
        let model = kind.model(widget);
        let provider = widget.local_settings.tui.background.provider.clone();
        let usage = widget.fork.background_usage.clone();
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
                    sample_suggestion(&handle, &request, &turn_id, kind, model, provider, usage)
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
        let options = TemporaryStructuredThreadOptions {
            kind: TemporaryThreadKind::PromptSuggestion,
            model: model.unwrap_or_else(|| widget.current_model().to_string()),
            model_provider: provider.unwrap_or_else(|| config.model_provider_id.clone()),
            cwd,
            active_permission_profile: None,
        };
        let (provider, service_tier) = if options.model_provider == config.model_provider_id {
            (
                Some(&config.model_provider),
                widget.current_service_tier().map(str::to_owned),
            )
        } else {
            (config.model_providers.get(&options.model_provider), None)
        };
        let low_supported = provider.is_some_and(|info| !info.is_openai())
            && widget
                .model_catalog()
                .catalogs
                .models(&Some(options.model_provider.clone()))
                .iter()
                .any(|preset| {
                    preset.model == options.model
                        && preset
                            .supported_reasoning_efforts
                            .iter()
                            .any(|level| level.effort == ReasoningEffortConfig::Low)
                });
        let effort = if rename || low_supported {
            Some(ReasoningEffortConfig::Low)
        } else {
            widget.current_reasoning_effort()
        };
        tokio::spawn(async move {
            // [ag] Stop the hidden turn on timeout without marking the user's request canceled.
            let deadline = tokio::time::Instant::now() + SUGGESTION_TIMEOUT;
            let cancellation = request.cancellation.child_token();
            let started = {
                let start =
                    start_prompt_thread(&handle, &request, options, service_tier, &cancellation);
                tokio::pin!(start);
                tokio::select! {
                    result = &mut start => result,
                    _ = tokio::time::sleep_until(deadline) => {
                        cancellation.cancel();
                        finish(request.clone(), None, None);
                        // A delayed fork response still needs to be detached.
                        if let Ok(id) = start.await {
                            unsubscribe_temporary_thread(&handle, id.to_string()).await;
                        }
                        return;
                    }
                }
            };
            let temporary_thread_id = match started {
                Ok(id) => id,
                Err(error) => {
                    if !request.cancellation.is_cancelled() {
                        tracing::warn!(%error, rename, "could not start temporary thread");
                    }
                    finish(request, None, None);
                    return;
                }
            };
            let thread = temporary_thread_id.to_string();

            let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
            let (registered, ready) = tokio::sync::oneshot::channel();
            events.send(AppEvent::PromptSuggestionStarted {
                backend_id,
                temporary_thread_id,
                sender,
                registered,
                request: SuggestionRequest {
                    cancellation: cancellation.clone(),
                    ..request.clone()
                },
            });
            let registered = tokio::select! {
                _ = cancellation.cancelled() => false,
                _ = tokio::time::sleep_until(deadline) => false,
                result = ready => result.is_ok(),
            };
            let text = if !registered {
                cancellation.cancel();
                unsubscribe_temporary_thread(&handle, thread).await;
                None
            } else {
                let (prompt, schema) = if let Sample::Rename(prompt) = kind {
                    (prompt, super::thread_title::thread_title_output_schema())
                } else {
                    let prompt = request.prompt("Return the message in the suggestion field.");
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
                let generation = run_temporary_structured_turn(
                    handle,
                    turn,
                    receiver,
                    cancellation.clone(),
                    Some((usage, if rename { "Titles" } else { "Suggestions" })),
                );
                tokio::pin!(generation);
                let result = tokio::select! {
                    result = &mut generation => result,
                    _ = tokio::time::sleep_until(deadline) => {
                        cancellation.cancel();
                        finish(request, Some(temporary_thread_id), None);
                        // Wait for the hidden turn to interrupt and detach.
                        let _ = generation.await;
                        return;
                    }
                };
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
