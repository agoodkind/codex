//! [ag] Transfer temporary chats through the private daemon channel only.

use crate::CodexThread;
use codex_history::RolloutItem;
use codex_protocol::protocol::AgentStatus;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::SessionMeta;
use codex_protocol::protocol::SessionMetaLine;
use codex_protocol::protocol::ThreadSettingsAppliedEvent;
use codex_protocol::protocol::TurnStartedEvent;
use codex_suspension_policy::checkpoint;
use codex_suspension_policy::checkpoint::Checkpoint;
use codex_suspension_policy::checkpoint::ChildHistory;
use std::sync::Arc;

struct Capture {
    checkpoint: Checkpoint,
    results: Vec<crate::PendingAgentMessage>,
    wake: Option<String>,
}

impl CodexThread {
    pub(super) fn begin_ephemeral_capture(&self) {
        self.session
            .services
            .thread_extension_data
            .remove::<Capture>();
    }

    pub(super) fn has_ephemeral_capture(&self, turn_id: Option<&str>) -> bool {
        let Some(capture) = self.session.services.thread_extension_data.get::<Capture>() else {
            return false;
        };
        let Ok(state) = self.session.state.try_lock() else {
            return false;
        };
        capture.checkpoint.matches(
            state.history.history_version(),
            state.history.input_sequence(),
            turn_id,
        ) && self
            .session
            .input_queue
            .temporary_results_for_update()
            .as_ref()
            == Some(&capture.results)
    }

    // The host owns the checkpoint before we claim any unread report.
    pub(super) fn confirm_ephemeral_capture(&self) {
        let Some(capture) = self
            .session
            .services
            .thread_extension_data
            .remove::<Capture>()
        else {
            return;
        };
        for result in &capture.results {
            if let Some(receipt) = result.consumed(self.session.thread_id) {
                receipt.confirm();
            }
        }
        if let Some(previous) = &capture.wake {
            self.session
                .services
                .local_agent_runtime
                .record_root_wake_after(previous.clone());
        }
    }

    pub(crate) fn restore_temporary_status(&self, status: AgentStatus) {
        self.session.agent_status.send_replace(status);
    }

    /// Capture one temporary chat after its model step and before ownership changes.
    /// The host must keep this history in memory and refuse release on encoding failure.
    pub async fn ephemeral_history_for_update(&self) -> Option<Vec<RolloutItem>> {
        let session = &self.session;
        let config = self.config_snapshot().await;
        if !checkpoint::can_capture(
            config.ephemeral,
            session.live_thread().is_some(),
            session.is_hosted_worker(),
            self.session_source().is_non_root_agent(),
            self.session_source().parent_thread_id().is_some(),
        ) {
            return None;
        }
        let active = {
            let turn = session.active_turn.lock().await;
            match turn.as_ref() {
                Some(turn) => Some(Arc::clone(&turn.running()?.turn_context)),
                None => None,
            }
        };
        let (revision, sequence, metadata) = {
            let state = session.state.lock().await;
            (
                state.history.history_version(),
                state.history.input_sequence(),
                session.compaction_resume_metadata(&state),
            )
        };
        let mut history = self.live_fork_history().await;
        let RolloutItem::Compacted(checkpoint) = history.first_mut()? else {
            return None;
        };
        let previous = metadata.last_started_turn_id.clone();
        checkpoint.resume_metadata = Some(metadata);
        let results = session.input_queue.temporary_results_for_update()?;
        let wake = if checkpoint::needs_wake_check(active.is_some(), results.len())
            && (session.has_outstanding_durable_sleep()
                || session.should_wake_on_agent_messages().await)
        {
            Some(previous.clone()?)
        } else {
            None
        };
        let settings = self.thread_settings_snapshot().await;
        let source = &config.session_source;
        let meta = SessionMeta {
            session_id: self.startup_metadata().session_id,
            id: session.thread_id,
            forked_from_id: config.forked_from_thread_id,
            parent_thread_id: config.parent_thread_id,
            timestamp: chrono::Utc::now().to_rfc3339(),
            cwd: settings.cwd.to_path_buf(),
            runtime_workspace_roots: settings
                .runtime_workspace_roots
                .as_ref()
                .map(|roots| roots.iter().map(|root| root.to_path_buf()).collect()),
            originator: config.originator,
            cli_version: self.startup_metadata().cli_version.clone(),
            source: source.clone(),
            thread_source: config.thread_source,
            agent_nickname: source.get_nickname(),
            agent_role: source.get_agent_role(),
            agent_path: source.get_agent_path().map(|path| path.to_string()),
            model_provider: Some(config.model_provider_id),
            base_instructions: Some(session.get_base_instructions().await),
            dynamic_tools: Some(session.dynamic_tools().await.to_vec()),
            selected_capability_roots: session.services.selected_capability_roots.clone(),
            history_mode: config.history_mode,
            multi_agent_version: self.multi_agent_version(),
            ..Default::default()
        };
        history.insert(
            0,
            RolloutItem::SessionMeta(Box::new(SessionMetaLine { meta, git: None })),
        );
        history.push(RolloutItem::EventMsg(EventMsg::ThreadSettingsApplied(
            ThreadSettingsAppliedEvent {
                thread_id: Some(session.thread_id),
                thread_settings: settings,
            },
        )));
        if let Some(context) = &active {
            history.push(RolloutItem::EventMsg(EventMsg::TurnStarted(
                TurnStartedEvent {
                    turn_attribution: Some(context.attribution()),
                    turn_id: context.sub_id.clone(),
                    client_turn_id: context.client_turn_id.clone(),
                    root_turn_id: Some(context.root_turn_id()),
                    trace_id: context.trace_id.clone(),
                    started_at: context.turn_timing_state.started_at_unix_secs().await,
                    model_context_window: context.model_context_window(),
                    collaboration_mode_kind: context.mode(),
                },
            )));
        }
        if let ChildHistory::RecordStatus(turn_id) = checkpoint::child_history(
            active.is_some(),
            source.parent_thread_id().is_some(),
            previous,
        ) {
            let status = self.agent_status().await;
            let event = match status {
                AgentStatus::Interrupted => {
                    EventMsg::TurnAborted(codex_protocol::protocol::TurnAbortedEvent {
                        turn_id: Some(turn_id),
                        reason: codex_protocol::protocol::TurnAbortReason::Interrupted,
                        error: None,
                        client_turn_id: None,
                        root_turn_id: None,
                        started_at: None,
                        completed_at: None,
                        duration_ms: None,
                    })
                }
                AgentStatus::Completed(_) | AgentStatus::Errored(_) => {
                    let (last_agent_message, error) = match status {
                        AgentStatus::Completed(message) => (message, None),
                        AgentStatus::Errored(message) => (
                            None,
                            Some(codex_protocol::protocol::ErrorEvent {
                                message,
                                codex_error_info: None,
                                misalignment: None,
                            }),
                        ),
                        _ => return None,
                    };
                    EventMsg::TurnComplete(codex_protocol::protocol::TurnCompleteEvent {
                        turn_id,
                        last_agent_message,
                        error,
                        client_turn_id: None,
                        root_turn_id: None,
                        started_at: None,
                        completed_at: None,
                        duration_ms: None,
                        time_to_first_token_ms: None,
                    })
                }
                _ => return None,
            };
            history.push(RolloutItem::EventMsg(event));
        }
        let config = session.get_config().await;
        for result in &results {
            let item = crate::session::session::Session::inter_agent_history_item(result, &config);
            history.push(RolloutItem::InterAgentCommunicationMetadata {
                trigger_turn: false,
            });
            history.push(RolloutItem::ResponseItem(
                codex_history::ResponseItemEnvelope::new(item),
            ));
        }
        session.services.thread_extension_data.insert(Capture {
            results,
            wake,
            checkpoint: Checkpoint {
                revision,
                sequence,
                turn: active.map(|turn| turn.sub_id.clone()),
            },
        });
        Some(history)
    }
}
