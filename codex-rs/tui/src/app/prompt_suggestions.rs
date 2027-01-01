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
use codex_prompt_suggestions::Generation;
use codex_prompt_suggestions::Output as SuggestionOutput;
use codex_prompt_suggestions::SUGGESTION_TIMEOUT;
use codex_prompt_suggestions::background;
use codex_prompt_suggestions::background::Event as PromptEvent;
use codex_prompt_suggestions::background::Route;
use codex_protocol::models::BUILT_IN_PERMISSION_PROFILE_READ_ONLY;
#[cfg(test)]
use serde_json::json;

mod adapter;
pub(super) use adapter::sample_suggestion;
pub(super) mod cache;
pub(super) use cache::TurnSuggestion;

pub(super) enum Sample<'a> {
    Suggestion,
    Rename(String),
    Review(&'a str),
}

impl Sample<'_> {
    fn output(&self) -> SuggestionOutput {
        match self {
            Self::Suggestion => SuggestionOutput::Suggestion,
            Self::Rename(_) | Self::Review(_) => SuggestionOutput::Title,
        }
    }

    pub(super) fn target(&self, widget: &ChatWidget) -> (Option<String>, Option<String>) {
        let settings = &widget.local_settings.tui;
        self.output().target(
            settings.suggestion_target(),
            settings.title_target(),
            widget.current_model(),
        )
    }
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
        let event = match notification {
            ServerNotification::ThreadStarted(started) => PromptEvent::Started {
                ephemeral: started.thread.ephemeral,
                suggestion: matches!(started.thread.thread_source.as_ref(),
                    Some(ThreadSource::Feature(feature)) if feature == SuggestionOutput::Suggestion.feature()),
            },
            ServerNotification::ItemCompleted(_) => PromptEvent::ItemCompleted,
            ServerNotification::TurnCompleted(_) => PromptEvent::TurnCompleted,
            ServerNotification::ThreadTokenUsageUpdated(_) => PromptEvent::Usage,
            ServerNotification::ThreadProviderRateLimitsUpdated(_) => PromptEvent::ProviderLimits,
            _ => PromptEvent::Other,
        };
        let state = &mut self.threads.fork;
        let sender = state.prompt_requests.get(&key);
        let route = background::route(
            &mut state.hidden_prompt_threads,
            key,
            sender.is_some(),
            event,
        );
        if route == Route::Forward
            && let Some(sender) = sender
            && sender.send(notification.clone()).is_err()
        {
            state.prompt_requests.remove(&key);
        }
        route != Route::Visible
    }

    // [ag] A rename is independent of automatic prompt suggestions and their cache.
    pub(super) async fn suggest_thread_name(
        &mut self,
        app_server: &mut AppServerSession,
        thread_id: ThreadId,
        request_id: uuid::Uuid,
    ) {
        use codex_title_policy::RenameReadiness;

        match codex_title_policy::rename_readiness(
            self.chat_widget.thread_id() == Some(thread_id),
            self.chat_widget.background_model_available(),
            self.chat_widget.workspace_pending(),
        ) {
            RenameReadiness::Stale => return,
            RenameReadiness::WaitingForWorkspace => {
                self.chat_widget.set_generating_title(false);
                self.chat_widget.report_pending_workspace("rename");
                return;
            }
            RenameReadiness::ProviderUnavailable => {
                self.chat_widget.set_generating_title(false);
                self.chat_widget.add_error_message(
                    "Choose an available provider before running /rename.".into(),
                );
                return;
            }
            RenameReadiness::Ready => {}
        }
        self.cancel_thread_title_generation(thread_id);
        let turn_id = if let Some(channel) = self.threads.thread_event_channels.get(&thread_id) {
            // A resumed snapshot can include an older unfinished turn. Sampling requires
            // the newest turn, including when that turn is still in progress.
            channel.store.lock().await.latest_turn_id.clone()
        } else {
            None
        };
        if !codex_title_policy::has_rename_context(
            turn_id.as_ref(),
            self.chat_widget.has_inherited_prompt_context(),
        ) {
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
            request.retarget(store.active_turn_id(), store.latest_turn_id.as_deref());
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
        let (provider, model) = kind.target(widget);
        let usage = widget.fork.background_usage.clone();
        let title_request = title_cancel.map(|cancel| {
            (
                cancel,
                format!(
                    "{} / {}",
                    provider
                        .as_deref()
                        .unwrap_or(&widget.config_ref().model_provider_id),
                    model.as_deref().unwrap_or_else(|| widget.current_model())
                ),
            )
        });
        let completion = events.clone();
        let finish = move |request: SuggestionRequest,
                           temporary_thread_id,
                           text: Option<String>| {
            if let Some((cancellation, target)) = title_request {
                completion.send(AppEvent::GeneratedThreadTitle {
                    backend_id,
                    cancellation,
                    thread_id: request.thread_id,
                    temporary_thread_id,
                    destination: ThreadTitleDestination::RenameSuggestion { request_id: request.id },
                    result: text.ok_or_else(|| format!("Could not generate a title with {target}. Check Chat title model in /config or specify a title with /rename.")),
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
        match request.generation(
            temporary_side,
            matches!(&handle, AppServerRequestHandle::Cloud(_)),
            provider.is_some(),
        ) {
            Generation::UnsupportedProvider => {
                tracing::warn!(
                    "Configured background providers require a local or remote app server."
                );
                finish(request, None, None);
                return;
            }
            Generation::Sample(turn_id) => {
                tokio::spawn(async move {
                    let text = sample_suggestion(
                        &handle, &request, &turn_id, kind, model, provider, usage,
                    )
                    .await;
                    finish(request, None, text);
                });
                return;
            }
            Generation::Temporary => {}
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
        let (provider, service_tier) = background::provider(
            &options.model_provider,
            &config.model_provider_id,
            &config.model_provider,
            widget.current_service_tier(),
            || config.model_providers.get(&options.model_provider),
        );
        let low = background::use_low_effort(
            rename,
            provider.is_some_and(|info| !info.is_openai()),
            || {
                widget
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
                    })
            },
        );
        let effort = if low {
            Some(ReasoningEffortConfig::Low)
        } else {
            widget.current_reasoning_effort()
        };
        adapter::TemporarySuggestion {
            handle,
            events,
            backend_id,
            request,
            options,
            service_tier,
            kind,
            effort,
            usage,
        }
        .spawn(finish);
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
