use super::*;

// [ag] The server preserves the source prompt and intercepts tool calls before execution.
pub(in crate::app) async fn sample_suggestion(
    handle: &AppServerRequestHandle,
    request: &SuggestionRequest,
    turn_id: &str,
    kind: Sample<'_>,
    model: Option<String>,
    model_provider: Option<String>,
    usage: crate::token_usage::BackgroundUsage,
) -> Option<String> {
    let output = kind.output();
    let rename = output == SuggestionOutput::Title;
    let deadline = tokio::time::Instant::now() + SUGGESTION_TIMEOUT;
    if model_provider.is_some() && matches!(handle, AppServerRequestHandle::Remote(_)) {
        let providers = tokio::select! {
            _ = request.cancellation.cancelled() => return None,
            _ = tokio::time::sleep_until(deadline) => return None,
            page = super::super::provider::rpc::list_providers(handle) => page,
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
            output_schema: rename.then(super::super::thread_title::thread_title_output_schema),
            model_provider,
            model,
            prompt: match kind {
                Sample::Rename(prompt) => prompt,
                Sample::Review(title) => super::super::thread_title::review_prompt(title),
                Sample::Suggestion => request.prompt("Return only the suggested message."),
            },
            effort: Some(ReasoningEffortConfig::Low),
            thread_source: Some(ThreadSource::Feature(output.feature().to_owned())),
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
                usage.record(output.usage_label(), row);
            }
            return output.sample_text(turn_id, &response.source_turn_id, response.text);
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
                    thread_source: Some(ThreadSource::Feature(
                        SuggestionOutput::Suggestion.feature().to_owned(),
                    )),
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

pub(super) struct TemporarySuggestion {
    pub(super) handle: AppServerRequestHandle,
    pub(super) events: AppEventSender,
    pub(super) backend_id: crate::backend_id::BackendId,
    pub(super) request: SuggestionRequest,
    pub(super) options: TemporaryStructuredThreadOptions,
    pub(super) service_tier: Option<String>,
    pub(super) kind: Sample<'static>,
    pub(super) effort: Option<ReasoningEffortConfig>,
    pub(super) usage: crate::token_usage::BackgroundUsage,
}

impl TemporarySuggestion {
    pub(super) fn spawn(
        self,
        finish: impl FnOnce(SuggestionRequest, Option<ThreadId>, Option<String>) + Send + 'static,
    ) {
        let Self {
            handle,
            events,
            backend_id,
            request,
            options,
            service_tier,
            kind,
            effort,
            usage,
        } = self;
        let output = kind.output();
        let rename = output == SuggestionOutput::Title;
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
                    (
                        prompt,
                        super::super::thread_title::thread_title_output_schema(),
                    )
                } else {
                    request.structured_prompt()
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
                    Some((usage, output.usage_label())),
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
                result.ok().and_then(|text| output.temporary_text(text))
            };
            finish(request, Some(temporary_thread_id), text);
        });
    }
}
