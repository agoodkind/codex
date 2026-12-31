//! [ag] Retry transient failures before a client reopens the recovering chat.
//! Permissions and the saved local executor selection must match the resumed runtime.

use super::ThreadRequestProcessor;
use crate::daemon_threads::approvals::ApprovalRecovery;
use crate::error_code::INTERNAL_ERROR_CODE;
use crate::error_code::OVERLOADED_ERROR_CODE;
use crate::handoff::VerifiedTurn;
use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::UpgradeContext;
use codex_core::CodexThread;
use codex_core::NotSubmittedReason;
use codex_core::TurnInput;
use codex_core::TurnInputRequest;
use codex_core::TurnInputSubmission;
use codex_core::TurnStartOptions;
use codex_core::context::ContextualUserFragment;
use codex_core::context::InternalContextSource;
use codex_core::context::InternalModelContextFragment;
use codex_protocol::ThreadId;
use codex_rollout::RolloutItem;
pub(crate) use codex_turn_recovery::DaemonRecovery;
use codex_turn_recovery::PendingApprovals;
use codex_turn_recovery::RecoveryOutcome;
use codex_turn_recovery::Runtime;
use codex_turn_recovery::recovery_context;
use codex_turn_recovery::should_record_declined_interruption;
use codex_turn_recovery::unfinished_turn;
use std::sync::Arc;

#[cfg(test)]
#[path = "daemon_continuation_tests.rs"]
mod recovery_tests;

impl ThreadRequestProcessor {
    async fn saved_turn(&self, id: &str, expected: Option<&str>) -> Option<VerifiedTurn> {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(recovery) = self.thread_state_manager.recovery.get() {
            match recovery
                .interrupted(id, expected, self.state_db.as_deref())
                .await
            {
                Ok(result) => return result,
                Err(error) => tracing::warn!(%error, "Could not verify the interrupted turn"),
            }
        }
        None
    }

    // [ag] A CLI hint requests a check of persisted evidence. It cannot authorize a new turn.
    pub(crate) async fn recover_from_history(&self, id: &str, expected: Option<&str>) {
        if let Some(saved) = self.saved_turn(id, expected).await {
            tracing::info!(thread_id = %id, from_cli = expected.is_some(), "Recovering an unfinished turn from history");
            let recovery = DaemonRecovery {
                turn: Some(saved.turn),
                checkpoint: None,
                interrupted_at_ms: Some(saved.exited_ms),
            };
            Box::pin(self.resume_daemon_thread(id.to_owned(), recovery, None, None)).await;
        }
    }

    pub(crate) async fn restore_daemon_thread(
        &self,
        thread_id: String,
        saved: Option<InterruptedTurn>,
        checkpoint: Option<Vec<u8>>,
        tools: Option<codex_config::TuiTools>,
        review: Option<UpgradeContext>,
        interrupted_at_ms: Option<u64>,
    ) {
        // A new turn can start after the last full checkpoint. Keep detailed recovery
        // information only when it still refers to the latest unfinished turn.
        let mut recovery = DaemonRecovery {
            turn: saved,
            checkpoint,
            interrupted_at_ms,
        };
        let mut review = review;
        if interrupted_at_ms.is_none()
            && let Some(latest) = self.saved_turn(&thread_id, None).await
        {
            recovery.update(latest, &mut review);
        }
        self.resume_daemon_thread(thread_id, recovery, tools, review)
            .await;
    }

    async fn resume_daemon_thread(
        &self,
        thread_id: String,
        recovery: DaemonRecovery,
        tools: Option<codex_config::TuiTools>,
        review: Option<UpgradeContext>,
    ) {
        let params = codex_app_server_protocol::ThreadResumeParams {
            thread_id: thread_id.clone(),
            config: tools.map(|tools| tools.overrides()),
            exclude_turns: true,
            ..Default::default()
        };
        let recovery = Arc::new(recovery);
        let result = retry_recovery(
            || {
                self.thread_resume(
                    super::ThreadResumeTarget::DaemonRecovery(Arc::clone(&recovery)),
                    params.clone(),
                    None,
                    None,
                    codex_protocol::mcp::ClientMcpExtensions::default(),
                )
            },
            |result| {
                result.as_ref().is_err_and(|err| {
                    matches!(err.code, INTERNAL_ERROR_CODE | OVERLOADED_ERROR_CODE)
                        || err.message == super::thread_closing_for_resume(&thread_id).message
                })
            },
        )
        .await;
        if let Err(err) = result {
            tracing::warn!(%thread_id, code = err.code, "Failed to restore saved daemon thread");
        } else if let Some(review) = review {
            self.review_daemon_interruption(&thread_id, review).await;
        }
    }

    pub(super) async fn restore_daemon_turn(
        &self,
        target: &super::ThreadResumeTarget,
        thread: &CodexThread,
        cold: bool,
    ) -> Result<(), codex_app_server_protocol::JSONRPCErrorError> {
        let super::ThreadResumeTarget::DaemonRecovery(recovery) = target else {
            return Ok(());
        };
        let thread_id = thread.startup_metadata().thread_id;
        let mut saved = recovery.turn.clone();
        if let Some(bytes) = &recovery.checkpoint
            && thread
                .restore_code_mode_for_update(bytes.clone())
                .await
                .is_err()
        {
            let Some(upgrade) = saved.as_mut().and_then(|turn| turn.upgrade.as_mut()) else {
                return Err(super::internal_error("Could not restore Code Mode values"));
            };
            tracing::warn!(%thread_id, "Could not restore Code Mode values. Resuming from saved history.");
            upgrade.settings = serde_json::Value::Null;
        }
        if cold {
            thread
                .emit_thread_idle_lifecycle_if_idle(codex_extension_api::ThreadIdleCause::Completed)
                .await;
        }
        let Some(saved) = saved else {
            return Ok(());
        };
        match self
            .thread_state_manager
            .daemon_threads
            .claim_approval_recovery(thread_id, &saved.turn_id)
        {
            ApprovalRecovery::Claimed => {
                tracing::info!(%thread_id, turn_id = %saved.turn_id, "Chat approval already owns this recovery");
                return Ok(());
            }
            ApprovalRecovery::Restore(approvals) => {
                if Box::pin(self.restore_pending_chat_approvals(
                    thread,
                    saved.clone(),
                    recovery.interrupted_at_ms,
                    approvals,
                ))
                .await
                {
                    return Ok(());
                }
            }
            ApprovalRecovery::Question(question) => {
                self.finish_daemon_turn_continuation(
                    thread,
                    &saved,
                    recovery.interrupted_at_ms,
                    None,
                    Some(&question),
                )
                .await;
                return Ok(());
            }
            ApprovalRecovery::Continue => {}
        }
        self.finish_daemon_turn_continuation(
            thread,
            &saved,
            recovery.interrupted_at_ms,
            None,
            None,
        )
        .await;
        Ok(())
    }

    async fn finish_daemon_turn_continuation(
        &self,
        thread: &CodexThread,
        saved: &InterruptedTurn,
        interrupted_at_ms: Option<u64>,
        approval_notes: Option<String>,
        question: Option<&codex_core::UpdateQuestion>,
    ) {
        let thread_id = thread.startup_metadata().thread_id;
        let outcome = retry_recovery(
            || {
                Self::continue_daemon_turn(
                    thread,
                    saved,
                    interrupted_at_ms,
                    approval_notes.as_deref(),
                    question,
                )
            },
            |outcome| *outcome == RecoveryOutcome::RetryableFailure,
        )
        .await;
        match outcome {
            RecoveryOutcome::Started { turn_id } => {
                tracing::info!(%thread_id, %turn_id, original_turn_id = %saved.turn_id,
                    update_id = saved.upgrade.as_ref().map(|ctx| ctx.update_id.as_str()),
                    "Started a continuation after the daemon restarted");
            }
            RecoveryOutcome::RetryableFailure | RecoveryOutcome::PermanentFailure => {
                tracing::warn!(%thread_id, ?outcome, "Could not resume the interrupted turn");
                if should_record_declined_interruption(&outcome, saved) {
                    let event = interruption_event(saved, interrupted_at_ms);
                    if let Err(err) = thread.append_rollout_items(&[event]).await {
                        tracing::warn!(%thread_id, %err, "Could not record the update interruption");
                    }
                }
                crate::extensions::send_thread_warning(
                    &self.outgoing,
                    &self.thread_state_manager,
                    thread_id,
                    "Codex could not resume this task. Check the last operation before retrying."
                        .to_owned(),
                )
                .await;
            }
            _ => {
                if should_record_declined_interruption(&outcome, saved) {
                    let event = interruption_event(saved, interrupted_at_ms);
                    if let Err(err) = thread.append_rollout_items(&[event]).await {
                        tracing::warn!(%thread_id, %err, "Could not record the update interruption");
                    }
                }
                tracing::debug!(%thread_id, ?outcome, "Skipped recovery continuation");
            }
        }
    }

    /// Re-registers unexecuted pending `codex_threads` approvals in `outgoing` and waits
    /// for a client response before continuing the interrupted turn.
    async fn restore_pending_chat_approvals(
        &self,
        thread: &CodexThread,
        saved: InterruptedTurn,
        interrupted_at_ms: Option<u64>,
        approvals: Vec<crate::daemon_threads::approvals::PendingChatToolApproval>,
    ) -> bool {
        let thread_id = thread.startup_metadata().thread_id;
        let Some(path) = thread.rollout_path() else {
            return false;
        };
        let Ok((history, _, _)) = codex_rollout::RolloutRecorder::load_rollout_items(&path).await
        else {
            return false;
        };
        let Ok(start) = unfinished_turn(&history, &saved.turn_id) else {
            return false;
        };
        let pending = PendingApprovals::new(thread_id, &saved.turn_id, &history[start..]);
        let daemon_threads = Arc::clone(&self.thread_state_manager.daemon_threads);
        let valid: Vec<_> = approvals
            .into_iter()
            .filter(|approval| {
                pending.matches(
                    approval.thread_id,
                    approval.turn_id.as_deref(),
                    &approval.call_id,
                ) && !daemon_threads.is_call_started(thread_id, &approval.call_id)
            })
            .collect();
        if valid.is_empty() {
            return false;
        }
        let Ok(thread_handle) = self.thread_manager.get_thread(thread_id).await else {
            return false;
        };
        let thread_state = self.thread_state_manager.thread_state(thread_id).await;
        let subscribed = self
            .thread_state_manager
            .subscribed_connection_ids(thread_id)
            .await;
        let scoped_outgoing = crate::outgoing_message::ThreadScopedOutgoingMessageSender::new(
            Arc::clone(&self.outgoing),
            subscribed,
            thread_id,
        );
        // Register all pending approvals before returning so a reconnecting client sees them immediately.
        let mut pending_rx = Vec::with_capacity(valid.len());
        for approval in valid {
            let permission_guard = self
                .thread_watch_manager
                .note_permission_requested(&thread_id.to_string())
                .await;
            let (request_id, rx) = scoped_outgoing
                .send_request(
                    codex_app_server_protocol::ServerRequestPayload::McpServerElicitationRequest(
                        approval.elicitation.clone(),
                    ),
                )
                .await;
            daemon_threads.note_pending_approval(request_id.clone(), approval.clone());
            pending_rx.push((approval, request_id, rx, permission_guard));
        }
        let processor = self.clone();
        let responses = thread_state.lock().await.response_tasks.clone();
        responses.spawn(async move {
            let mut notes = Vec::new();
            for (approval, request_id, rx, permission_guard) in pending_rx {
                let parsed_response = match rx.await {
                    Ok(Ok(value)) => serde_json::from_value::<
                        codex_app_server_protocol::McpServerElicitationRequestResponse,
                    >(value)
                    .ok(),
                    _ => None,
                };
                daemon_threads.clear_pending_approval(&request_id);
                drop(permission_guard);
                match crate::daemon_threads::approvals::parse_restored_approval_decision(
                    parsed_response,
                ) {
                    crate::daemon_threads::approvals::RestoredApprovalDecision::Approved => {
                        match daemon_threads.execute_approved_tool(&approval).await {
                            Ok(output) => {
                                let status = if output.success { "succeeded" } else { "failed" };
                                notes.push(format!(
                                    "The user approved interrupted codex_threads::{} (call_id: {}) after the server restarted. Codex executed it once and it {status} with result: {}. Do not repeat this tool call for the same request.",
                                    approval.tool_name, approval.call_id, output.text
                                ));
                            }
                            Err(err) => {
                                notes.push(format!(
                                    "The user approved interrupted codex_threads::{} (call_id: {}) after the server restarted, but execution failed: {err}.",
                                    approval.tool_name, approval.call_id
                                ));
                            }
                        }
                    }
                    crate::daemon_threads::approvals::RestoredApprovalDecision::Declined => {
                        notes.push(format!(
                            "The user declined interrupted codex_threads::{} (call_id: {}) after the server restarted. Do not execute or repeat this action.",
                            approval.tool_name, approval.call_id
                        ));
                    }
                    crate::daemon_threads::approvals::RestoredApprovalDecision::Cancelled => {
                        let event = interruption_event(&saved, interrupted_at_ms);
                        if let Err(err) = thread_handle.append_rollout_items(&[event]).await {
                            tracing::warn!(%thread_id, %err, "Could not record cancelled approval interruption");
                        }
                        return;
                    }
                }
            }
            let summary = (!notes.is_empty()).then(|| notes.join("\n"));
            processor
                .finish_daemon_turn_continuation(
                    thread_handle.as_ref(),
                    &saved,
                    interrupted_at_ms,
                    summary,
                    None,
                )
                .await;
        });
        true
    }

    // [ag] A completed parent receives context for review without starting another turn.
    pub(crate) async fn review_daemon_interruption(&self, id: &str, review: UpgradeContext) {
        let Ok(thread_id) = ThreadId::from_string(id) else {
            return;
        };
        let Ok(thread) = self.thread_manager.get_thread(thread_id).await else {
            return;
        };
        if review.thread_id != id || thread.has_active_turn().await {
            return;
        }
        let message = ContextualUserFragment::into(InternalModelContextFragment::new(
            InternalContextSource::from_static("daemon_recovery"),
            codex_turn_recovery::review_context(&review),
        ));
        if let Err(err) = thread.inject_response_items(vec![message]).await {
            tracing::warn!(%thread_id, %err, "Could not save interrupted work for review");
        }
    }

    async fn continue_daemon_turn(
        thread: &CodexThread,
        saved: &InterruptedTurn,
        interrupted_at_ms: Option<u64>,
        approval_notes: Option<&str>,
        question: Option<&codex_core::UpdateQuestion>,
    ) -> RecoveryOutcome {
        let thread_id = thread.startup_metadata().thread_id;
        let Some(path) = thread.rollout_path() else {
            return RecoveryOutcome::Ineligible;
        };
        let history = match codex_rollout::RolloutRecorder::load_rollout_items(&path).await {
            Ok((history, _, _)) => history,
            Err(err) => {
                tracing::warn!(%thread_id, %err, "Failed to read interrupted turn history");
                return RecoveryOutcome::RetryableFailure;
            }
        };
        let start = match unfinished_turn(&history, &saved.turn_id) {
            Ok(start) => start,
            Err(reason) => return reason,
        };
        let Some(previous_context) = codex_turn_recovery::previous_context(&history, saved) else {
            return RecoveryOutcome::Ineligible;
        };
        let config = thread.config_snapshot().await;
        let runtime = Runtime {
            thread_id,
            environments: &config.environments,
            permissions: &config.permission_profile,
            approval: config.approval_policy,
        };
        if !runtime.allows(saved, previous_context) {
            return RecoveryOutcome::Ineligible;
        }
        if thread.has_active_turn().await {
            return RecoveryOutcome::AlreadyRunning;
        }
        if let Some(question) = question
            && PendingApprovals::new(thread_id, &saved.turn_id, &history[start..]).matches(
                thread_id,
                Some(&question.turn_id),
                &question.call_id,
            )
        {
            // Restore the original wait before sampling. A new continuation would cancel it.
            let mut data = codex_extension_api::ExtensionDataInit::new();
            data.insert(question.clone());
            let request = codex_core::RecoverTurnRequest {
                turn_id: saved.turn_id.clone(),
                thread_settings: Default::default(),
                trace: None,
                prompt_cache_ttl: None,
                cyber_access_program: saved.cyber_access_program,
            };
            return match thread
                .recover_turn_if_idle(codex_core::WithTurnExtensionData::new(request, data))
                .await
            {
                Ok(codex_core::StartIfIdleSubmission::Started { turn_id, .. }) => {
                    RecoveryOutcome::Started { turn_id }
                }
                Ok(codex_core::StartIfIdleSubmission::NotSubmitted {
                    reason: NotSubmittedReason::NotIdle,
                }) => RecoveryOutcome::RetryableFailure,
                Ok(codex_core::StartIfIdleSubmission::NotSubmitted { .. }) => {
                    RecoveryOutcome::Superseded
                }
                Err(err) => {
                    tracing::warn!(%thread_id, %err, "Could not resume the unanswered question");
                    if err.retry_delay(1).is_some() {
                        RecoveryOutcome::RetryableFailure
                    } else {
                        RecoveryOutcome::PermanentFailure
                    }
                }
            };
        }
        let mut prompt = recovery_context(saved, &history[start..]);
        if let Some(notes) = approval_notes {
            prompt.push('\n');
            prompt.push_str(notes);
        }
        let continuation = ContextualUserFragment::into(InternalModelContextFragment::new(
            InternalContextSource::from_static("daemon_recovery"),
            prompt,
        ));
        let request = TurnInputRequest::new(TurnInput::ResponseItem(continuation)).on_start(
            TurnStartOptions {
                turn_trigger: Some("daemon_recovery".to_string()),
                final_output_json_schema: saved.output_schema.clone(),
                service_tier: saved.service_tier.clone(),
                cyber_access_program: saved.cyber_access_program,
                root_turn_id: previous_context.root_turn_id.clone(),
                ..Default::default()
            },
        );
        match thread
            .continue_turn_if_idle(request, saved.turn_id.clone())
            .await
        {
            Ok(TurnInputSubmission::Started { turn_id, .. }) => {
                // History matches a late abort by turn ID. An unaccepted submission must leave
                // the original turn eligible for another recovery attempt.
                let event = interruption_event(saved, interrupted_at_ms);
                if let Err(err) = thread.append_rollout_items(&[event]).await {
                    tracing::warn!(%thread_id, %err, "Could not record the update interruption");
                }
                RecoveryOutcome::Started { turn_id }
            }
            Ok(TurnInputSubmission::NotSubmitted { reason }) => match reason {
                NotSubmittedReason::NotIdle => RecoveryOutcome::RetryableFailure,
                NotSubmittedReason::Superseded | NotSubmittedReason::PendingTriggerTurn => {
                    RecoveryOutcome::Superseded
                }
                _ => RecoveryOutcome::Ineligible,
            },
            Ok(TurnInputSubmission::Steered { .. } | TurnInputSubmission::Accepted) => {
                unreachable!("continuation must start or decline")
            }
            Err(err) => {
                tracing::warn!(%thread_id, %err, "Recovery continuation failed");
                if err.retry_delay(1).is_some() {
                    RecoveryOutcome::RetryableFailure
                } else {
                    RecoveryOutcome::PermanentFailure
                }
            }
        }
    }
}

fn interruption_event(saved: &InterruptedTurn, interrupted_at_ms: Option<u64>) -> RolloutItem {
    codex_turn_recovery::interruption_event(
        saved,
        codex_build_info::runtime_version(),
        interrupted_at_ms,
        chrono::Utc::now().timestamp_millis() as u64,
    )
}

async fn retry_recovery<T, F: Future<Output = T>>(
    mut attempt: impl FnMut() -> F,
    should_retry: impl Fn(&T) -> bool,
) -> T {
    for delay in codex_turn_recovery::RETRY_DELAYS {
        let outcome = attempt().await;
        if !should_retry(&outcome) {
            return outcome;
        }
        tokio::time::sleep(delay).await;
    }
    attempt().await
}
