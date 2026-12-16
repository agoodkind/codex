use super::handlers;
use super::input_queue::PendingInputInFlight;
use super::session::Session;
use super::turn_context::TurnContext;
use crate::agent::control::AgentTreeShutdownState;
use crate::codex_thread::CodexThread;
use crate::state::RunningTask;
use crate::state::TaskKind;
use crate::thread_manager::AgentTreeShutdownFailure;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::protocol::Event;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::turn_input::SuspendTurnOutcome;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::warn;

pub(crate) mod command;
mod ephemeral;
pub(super) mod question;
use question::PendingQuestion;
mod tree;

// [ag] Each attempt owns one registration until its caller drops or commits the pause.
struct UpdateRequest {
    questions: bool,
    owner: std::sync::Weak<()>,
    allow_stream: bool,
    ready: Mutex<Option<oneshot::Sender<UpdatePause>>>,
}

// [ag] The task keeps its pause until tree shutdown detaches and cancels it,
// even if the caller drops its wait for the writers.
struct CommittedUpdate {
    _pause: UpdatePause,
}

impl UpdatePause {
    fn matches(&self, active: &crate::state::ActiveTurn) -> bool {
        let Some(task) = active.task.as_ref() else {
            return false;
        };
        task.kind == TaskKind::Regular
            && task.turn_context.sub_id == self.turn_id
            && !task.cancellation_token.is_cancelled()
            && task
                .turn_context
                .extension_data
                .get::<CommittedUpdate>()
                .is_none()
            && !self.release.is_closed()
            && task
                .turn_context
                .extension_data
                .get::<MissingToolResult>()
                .is_none()
            && active.finishing.is_none()
            && !active
                .sampling_interrupt
                .as_ref()
                .is_some_and(super::SamplingInterrupt::is_requested)
            && match &self.question {
                Some(question)
                    if matches!(question.action, question::PendingAction::Permissions { .. }) =>
                {
                    active.prompts.permissions.contains_only(question.id)
                        && active.prompts.questions.is_empty()
                }
                Some(question)
                    if matches!(question.action, question::PendingAction::Command { .. }) =>
                {
                    active.prompts.questions.is_empty() && active.prompts.permissions.is_empty()
                }
                Some(question) => {
                    active.prompts.questions.contains_only(question.id)
                        && active.prompts.permissions.is_empty()
                }
                None => {
                    active.prompts.questions.is_empty() && active.prompts.permissions.is_empty()
                }
            }
    }
}

pub(crate) struct UpdatePause {
    question: Option<PendingQuestion>,
    turn_id: String,
    release: oneshot::Sender<()>,
    _owner: Arc<()>,
}

pub(super) struct MissingToolResult;

/// [ag] A deferred update leaves the original session available for input.
#[derive(Debug, PartialEq, Eq)]
pub enum IdleUpdateOutcome {
    Released { wake_root_after: Option<String> },
    Deferred(IdleUpdateBlocker),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleUpdateBlocker {
    ActiveTurn,
    BackgroundWork,
    LiveCommand,
    PendingMail,
    ActiveChild,
    OutstandingWrites,
    IncompleteHistory,
    ShuttingDown,
}

pub(crate) enum IdleUpdateTarget {
    Child,
    Cleanup,
    Transfer,
}

pub(crate) enum IdleUpdateDecision {
    Deferred(IdleUpdateBlocker),
    Shutdown,
    Suspend(Arc<AgentTreeShutdownState>),
}

impl CodexThread {
    // [ag] Inspect delays without changing command reservations or pausing a turn.
    pub async fn update_activity(&self) -> Option<&'static str> {
        let session = &self.session;
        if session.conversation.reserve_idle_voice().is_none() {
            Some("voice")
        } else if super::async_compaction::running(session).await {
            Some("compaction")
        } else if session.services.code_mode_service.has_active_cells() {
            Some("tool")
        } else if !session
            .services
            .unified_exec_manager
            .startup_publications
            .is_empty()
        {
            Some("terminalStart")
        } else if !session.approval_publications.is_empty()
            || *session.subscribe_elicitation_pause_state().borrow()
        {
            Some("approval")
        } else if self.has_active_turn().await {
            Some("activeTurn")
        } else {
            None
        }
    }

    // [ag] The residency guard excludes new deliveries while a worker unloads.
    pub(crate) async fn can_evict_for_update(&self) -> bool {
        !has_background_work(&self.session).await
            && self
                .session
                .services
                .unified_exec_manager
                .list_processes()
                .await
                .is_empty()
            && self.session.input_queue.can_evict_for_update().await
    }

    /// [ag] Cleanup cannot promise a successor to consume pending results.
    pub async fn shutdown_if_idle_for_update(&self) -> CodexResult<bool> {
        let target = if self.session_source.is_non_root_agent() || self.session.is_hosted_worker() {
            IdleUpdateTarget::Child
        } else {
            IdleUpdateTarget::Cleanup
        };
        Ok(matches!(
            self.request_idle_update(target).await?,
            IdleUpdateOutcome::Released { .. }
        ))
    }

    /// [ag] Save unread reports and wait for the old writer before transferring a root.
    pub async fn release_idle_for_update(&self) -> CodexResult<IdleUpdateOutcome> {
        if self.session_source.is_non_root_agent()
            || self.session.is_hosted_worker()
            || self.session.live_thread().is_none()
        {
            return Err(CodexErr::InvalidRequest(
                "An idle update requires a persistent local root".into(),
            ));
        }
        self.request_idle_update(IdleUpdateTarget::Transfer).await
    }

    async fn request_idle_update(
        &self,
        target: IdleUpdateTarget,
    ) -> CodexResult<IdleUpdateOutcome> {
        let (reply, result) = oneshot::channel();
        self.io
            .submit_with_id(Box::new(super::Submission {
                id: super::new_submission_id(),
                op: super::SubmissionOp::ShutdownIdleForUpdate { target, reply },
                turn_extension_init: None,
                trace: None,
                parent_turn_id: None,
                root_turn_id: None,
                residency_guard: None,
                message_delivery: None,
            }))
            .await?;
        let decision = tokio::select! {
            biased;
            result = result => result.map_err(|_| CodexErr::InternalAgentDied)??,
            () = self.io.session_loop_termination.clone() => return Err(CodexErr::InternalAgentDied),
        };
        // The session loop must finish its own shutdown before the tree can drain.
        let wake_root_after = match decision {
            IdleUpdateDecision::Deferred(reason) => return Ok(IdleUpdateOutcome::Deferred(reason)),
            IdleUpdateDecision::Shutdown => {
                self.io.session_loop_termination.clone().await;
                None
            }
            IdleUpdateDecision::Suspend(shutdown) => {
                self.io.session_loop_termination.clone().await;
                shutdown.suspended_tree().await?.wake_root_after
            }
        };
        Ok(IdleUpdateOutcome::Released { wake_root_after })
    }

    async fn request_update_pause(
        &self,
        expected_turn_id: &str,
        cancel: &CancellationToken,
        questions: bool,
        allow_stream: bool,
    ) -> Result<UpdatePause, SuspendTurnOutcome> {
        let (ready, paused) = oneshot::channel();
        let owner = Arc::new(());
        let (done, cancelled) = {
            let active = self.session.active_turn.lock().await;
            let Some(task) = active.as_ref().and_then(|turn| turn.task.as_ref()) else {
                return Err(SuspendTurnOutcome::NotActive);
            };
            let context = &task.turn_context;
            if context.sub_id != expected_turn_id || task.cancellation_token.is_cancelled() {
                return Err(SuspendTurnOutcome::NotActive);
            }
            if task.kind != TaskKind::Regular || context.realtime_active {
                return Err(SuspendTurnOutcome::UnsupportedTask);
            }
            if !context.extension_data.insert_if(
                UpdateRequest {
                    questions,
                    owner: Arc::downgrade(&owner),
                    allow_stream,
                    ready: Mutex::new(Some(ready)),
                },
                |old| old.is_none_or(|offer| offer.owner.upgrade().is_none()),
            ) {
                return Err(SuspendTurnOutcome::UnsupportedTask);
            }
            if questions {
                question::wake(context);
            }
            #[cfg(unix)]
            if allow_stream {
                context
                    .extension_data
                    .get_or_init(crate::unified_exec::CommandUpdates::default)
                    .request(&owner);
                context
                    .extension_data
                    .get_or_init(crate::unified_exec::host::response::Wake::default)
                    .0
                    .notify_one();
            }
            #[cfg(not(unix))]
            let _ = allow_stream;
            (
                Arc::clone(&task.done).notified_owned(),
                task.cancellation_token.clone(),
            )
        };
        tokio::select! {
            result = paused => result.map_err(|_| SuspendTurnOutcome::NotActive),
            () = cancel.cancelled() => Err(SuspendTurnOutcome::UnsupportedTask),
            () = done => Err(SuspendTurnOutcome::NotActive),
            () = cancelled.cancelled() => Err(SuspendTurnOutcome::NotActive),
        }
    }

    /// [ag] Wait for the named root turn to finish a model request and its tools.
    /// A successful suspension closes the writer without completing the turn.
    pub async fn suspend_for_update(
        &self,
        expected_turn_id: &str,
    ) -> CodexResult<SuspendTurnOutcome> {
        self.suspend_for_update_if(expected_turn_id, &CancellationToken::new(), async || true)
            .await
    }

    /// [ag] Check host requests after the tool batch finishes. A pending answer
    /// during the batch must still be able to resolve on the original session.
    pub async fn suspend_for_update_if(
        &self,
        expected_turn_id: &str,
        cancel: &CancellationToken,
        can_release: impl AsyncFnOnce() -> bool + Send,
    ) -> CodexResult<SuspendTurnOutcome> {
        if self.session_source.is_non_root_agent()
            || self.session.live_thread().is_none()
            || self.session.is_hosted_worker()
        {
            return Ok(SuspendTurnOutcome::UnsupportedTask);
        }
        let pause = match self
            .request_update_pause(expected_turn_id, cancel, false, false)
            .await
        {
            Ok(pause) => pause,
            Err(reason) => return Ok(reason),
        };
        if !can_release().await || cancel.is_cancelled() {
            return Ok(SuspendTurnOutcome::UnsupportedTask);
        }
        let (reply, result) = oneshot::channel();
        self.io
            .submit_with_id(Box::new(super::Submission {
                id: super::new_submission_id(),
                op: super::SubmissionOp::SuspendForUpdate { pause, reply },
                turn_extension_init: None,
                trace: None,
                parent_turn_id: None,
                root_turn_id: None,
                residency_guard: None,
                message_delivery: None,
            }))
            .await?;
        let outcome = tokio::select! {
            biased;
            result = result => result.map_err(|_| CodexErr::InternalAgentDied)??,
            () = self.io.session_loop_termination.clone() => return Err(CodexErr::InternalAgentDied),
        };
        if matches!(&outcome, SuspendTurnOutcome::Suspended { .. }) {
            self.io.session_loop_termination.clone().await;
        }
        Ok(outcome)
    }
}

async fn has_background_work(session: &Session) -> bool {
    session.conversation.reserve_idle_voice().is_none()
        || has_other_work(session, false).await
        || *session.subscribe_elicitation_pause_state().borrow()
}

async fn has_other_work(session: &Session, reviewing_command: bool) -> bool {
    super::async_compaction::running(session).await
        || session.services.code_mode_service.has_active_cells()
        || session
            .services
            .unified_exec_manager
            .startup_publications
            .len()
            != usize::from(reviewing_command)
        || session.approval_publications.len() != usize::from(reviewing_command)
}

// [ag] A turn submitted before this operation wins the race with shutdown.
#[expect(
    clippy::await_holding_invalid_type,
    reason = "[ag] Keep the root idle while checking its mailbox and closing child admission."
)]
pub(super) async fn close_idle_for_update(
    session: &Session,
    target: IdleUpdateTarget,
) -> CodexResult<IdleUpdateDecision> {
    use IdleUpdateDecision::Deferred;

    if has_background_work(session).await {
        return Ok(Deferred(IdleUpdateBlocker::BackgroundWork));
    }
    if !session
        .services
        .unified_exec_manager
        .list_processes()
        .await
        .is_empty()
    {
        return Ok(Deferred(IdleUpdateBlocker::LiveCommand));
    }
    let active = session.active_turn.lock().await;
    if active.is_some() {
        return Ok(Deferred(IdleUpdateBlocker::ActiveTurn));
    }
    if matches!(target, IdleUpdateTarget::Child) {
        if session.input_queue.has_pending_mailbox_items().await {
            return Ok(Deferred(IdleUpdateBlocker::PendingMail));
        }
        return Ok(IdleUpdateDecision::Shutdown);
    }
    let runtime = &session.services.local_agent_runtime;
    let transfer = matches!(target, IdleUpdateTarget::Transfer);
    if let Err(reason) = session
        .input_queue
        .close_root_for_update(runtime, transfer)
        .await
    {
        return Ok(Deferred(reason));
    }
    if transfer {
        let shutdown = runtime.request_suspension(session.thread_id)?;
        return Ok(IdleUpdateDecision::Suspend(shutdown));
    }
    runtime.request_shutdown();
    Ok(IdleUpdateDecision::Shutdown)
}

#[cfg(all(unix, test))]
pub(super) fn request_stream_pause_for_test(
    turn: &TurnContext,
) -> (Arc<()>, oneshot::Receiver<UpdatePause>) {
    let owner = Arc::new(());
    let (ready, paused) = oneshot::channel();
    turn.extension_data.insert(UpdateRequest {
        questions: false,
        owner: Arc::downgrade(&owner),
        allow_stream: true,
        ready: Mutex::new(Some(ready)),
    });
    turn.extension_data
        .get_or_init(crate::unified_exec::host::response::Wake::default)
        .0
        .notify_one();
    (owner, paused)
}

// [ag] The session loop can still process steering, answers and interrupts
// while the model loop waits for a suspension decision.
#[cfg(unix)]
pub(super) fn stream_pause_requested(context: &TurnContext) -> bool {
    context
        .extension_data
        .get::<UpdateRequest>()
        .is_some_and(|request| request.allow_stream && request.owner.upgrade().is_some())
}

pub(super) async fn pause_for_update(
    context: &TurnContext,
    cancellation: &CancellationToken,
) -> bool {
    pause_step(context, cancellation, None).await
}

async fn pause_step(
    context: &TurnContext,
    cancellation: &CancellationToken,
    question: Option<PendingQuestion>,
) -> bool {
    let Some(request) = context.extension_data.get::<UpdateRequest>() else {
        return false;
    };
    if question.is_some() && !request.questions {
        return false;
    }
    let Some(owner) = request.owner.upgrade() else {
        return false;
    };
    let Some(ready) = request
        .ready
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    else {
        return false;
    };
    let (release, resume) = oneshot::channel();
    if ready
        .send(UpdatePause {
            question,
            turn_id: context.sub_id.clone(),
            release,
            _owner: owner,
        })
        .is_err()
    {
        return false;
    }
    tokio::select! {
        () = cancellation.cancelled() => true,
        _ = resume => cancellation.is_cancelled(),
    }
}

#[expect(
    clippy::await_holding_invalid_type,
    reason = "[ag] Check pending input and detach the paused task under the same active-turn lock."
)]
pub(super) async fn suspend_turn_and_shutdown(
    session: &Arc<Session>,
    submission_id: String,
    update: Option<UpdatePause>,
) -> CodexResult<SuspendTurnOutcome> {
    let runtime = &session.services.local_agent_runtime;
    // Only the hosted root can defer. Tree suspension already fenced its members.
    let hosted_root = |task: &RunningTask| {
        task.turn_context.config.multi_agent_v2.disable_native_tools
            && runtime.suspension_root().is_none()
    };
    let ready = |task: &RunningTask| {
        if !hosted_root(task) {
            return task.kind == TaskKind::Regular;
        }
        // A graceful handoff must also preserve mail the sampler took off the queue.
        task.is_recovery_candidate()
            && task
                .turn_context
                .extension_data
                .get::<PendingInputInFlight>()
                .is_none()
    };
    let hosted_context = {
        let active = session.active_turn.lock().await;
        let Some(task) = active.as_ref().and_then(|turn| turn.task.as_ref()) else {
            return Ok(SuspendTurnOutcome::NotActive);
        };
        if !ready(task) {
            return Ok(SuspendTurnOutcome::UnsupportedTask);
        }
        hosted_root(task).then(|| Arc::clone(&task.turn_context))
    };

    // [ag] Recovery needs the original input and a restorable local environment.
    if let Some(pause) = &update
        && (session
            .interrupted_turn()
            .await
            .is_none_or(|(id, _, _)| id != pause.turn_id)
            || has_background_work(session).await
            || session
                .services
                .unified_exec_manager
                .has_uncollected_commands()
                .await)
    {
        return Ok(SuspendTurnOutcome::UnsupportedTask);
    }

    let live_thread = session.live_thread();
    if let Some(writer) = live_thread {
        writer.flush().await.map_err(|error| {
            CodexErr::Fatal(format!("flush before root turn suspension failed: {error}"))
        })?;
    }

    // A replacement task has not passed the preflight flush, even if it reused the ID.
    let mut turn = {
        let mut active = session.active_turn.lock().await;
        let Some(active_turn) = active.as_ref() else {
            return Ok(SuspendTurnOutcome::NotActive);
        };
        let Some(task) = active_turn.task.as_ref() else {
            return Ok(SuspendTurnOutcome::NotActive);
        };
        if !ready(task)
            || hosted_context
                .as_ref()
                .is_some_and(|context| !Arc::ptr_eq(&task.turn_context, context))
        {
            return Ok(SuspendTurnOutcome::UnsupportedTask);
        }
        // [ag] Only an approved in-memory checkpoint can replace a durable writer.
        if live_thread.is_none()
            && (!task.turn_context.config.ephemeral
                || task
                    .turn_context
                    .extension_data
                    .get::<CommittedUpdate>()
                    .is_none())
        {
            return Err(CodexErr::Fatal(
                "Cannot suspend a turn without a writer or temporary checkpoint".into(),
            ));
        }
        // [ag] Close admission last. Every earlier refusal leaves the task runnable.
        if let Some(pause) = &update
            && (!pause.matches(active_turn)
                || task.turn_context.launch_environment.vars()
                    != codex_protocol::launch_environment::EnvironmentSnapshot::current().vars()
                || !session.approval_publications.is_empty()
                || !active_turn.turn_state.lock().await.can_suspend_for_update()
                || session.input_queue.has_pending_mailbox_items().await
                || *session.subscribe_elicitation_pause_state().borrow()
                || !session.services.local_agent_runtime.close_for_root_update())
        {
            return Ok(SuspendTurnOutcome::UnsupportedTask);
        }
        active.take().ok_or_else(|| {
            CodexErr::Fatal("accepted root turn suspension had no running turn".to_string())
        })?
    };

    let task = turn.task.take().ok_or_else(|| {
        CodexErr::Fatal("accepted root turn suspension had no running task".to_string())
    })?;
    let turn_id = task.turn_context.sub_id.clone();
    // A suspended task emits no terminal outcome.
    drop(task.outcome_handoff);
    // Normal shutdown records a terminal turn event, preventing another worker from
    // recovering this turn under its original ID. Cancel the task without that event.
    task.cancellation_token.cancel();
    task.turn_context
        .turn_metadata_state
        .cancel_git_enrichment_task();
    let mut task_handle = task.handle.detach();
    // [ag] The paused task only needs to flush and exit. Never abort its final writes.
    if update.is_some()
        || task
            .turn_context
            .extension_data
            .get::<CommittedUpdate>()
            .is_some()
    {
        task_handle.await.map_err(|error| {
            CodexErr::Fatal(format!("paused turn task failed to exit: {error}"))
        })?;
    } else {
        match tokio::time::timeout(
            Duration::from_millis(crate::tasks::GRACEFULL_INTERRUPTION_TIMEOUT_MS),
            &mut task_handle,
        )
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                warn!(thread_id = %session.thread_id, %error, "suspended turn task exited abnormally");
            }
            Err(_) => {
                warn!(
                    thread_id = %session.thread_id,
                    "suspended turn task did not stop gracefully; aborting it"
                );
                task_handle.abort();
                let _ = task_handle.await;
            }
        }
    }
    // Save any initial input the task had not claimed so a new worker can recover the turn.
    let recorded = session
        .record_pending_initial_input(
            &task.turn_context,
            &turn.turn_state,
            /*abort_reason*/ None,
        )
        .await;
    if let Some(context) = hosted_context {
        session.record_pending_agent_mail(&context, &turn).await;
    }
    session.input_queue.clear_pending(&turn).await;

    // The root task has stopped without a terminal event. Fence new starts and stop every
    // other local session, even if the suspension caller disconnects during cleanup.
    // The host owns the separate tree-cleanup wait and any persistence-writer fencing.
    runtime.request_shutdown();

    // Stop all producers before flushing their final history and closing its writer.
    // If either persistence step fails, do not report success: the current worker
    // retains ownership until worker-failure recovery can take responsibility.
    handlers::shutdown_session_runtime(session).await;
    if let Some(writer) = live_thread {
        writer.flush().await.map_err(|error| {
            CodexErr::Fatal(format!("flush after root turn suspension failed: {error}"))
        })?;
        writer.shutdown().await.map_err(|error| {
            CodexErr::Fatal(format!("close suspended root turn writer failed: {error}"))
        })?;
    }
    recorded?;
    crate::agent::turn_metrics::record_suspension(&task.turn_context);
    // Announce completion only after extension cleanup and writer closure so a
    // replacement worker cannot write the same thread concurrently.
    session
        .deliver_event_raw(Event {
            id: submission_id,
            msg: EventMsg::ShutdownComplete,
        })
        .await;
    Ok(SuspendTurnOutcome::Suspended { turn_id })
}

pub(super) async fn stop_tree_member(session: &Arc<Session>) -> bool {
    let runtime = &session.services.local_agent_runtime;
    let submission_id = super::new_submission_id();
    let committed = session
        .active_turn
        .lock()
        .await
        .as_ref()
        .and_then(|turn| turn.task.as_ref())
        .is_some_and(|task| {
            task.turn_context
                .extension_data
                .get::<CommittedUpdate>()
                .is_some()
        });
    if let Some(root) = runtime.suspension_root()
        && (session.live_thread().is_some() || committed)
        && (root == session.thread_id
            || committed
            || session
                .multi_agent_version()
                .is_some_and(MultiAgentVersion::uses_v2_runtime)
                && session
                    .state
                    .lock()
                    .await
                    .session_configuration
                    .session_source
                    .get_agent_path()
                    .is_some())
    {
        match suspend_turn_and_shutdown(session, submission_id.clone(), /*update*/ None).await {
            Ok(SuspendTurnOutcome::Suspended { turn_id }) => {
                runtime.record_suspended_turn(session.thread_id, turn_id);
                return true;
            }
            Ok(SuspendTurnOutcome::NotActive | SuspendTurnOutcome::UnsupportedTask) => {}
            Err(error) => {
                runtime.record_shutdown_failure(AgentTreeShutdownFailure::operation_failed(
                    "tree_suspension",
                    "suspend_regular_turn",
                    Some(session.thread_id),
                    "suspension_failed",
                ));
                warn!(thread_id = %session.thread_id, %error, "failed to suspend agent turn");
            }
        }
    }
    handlers::shutdown(session, submission_id).await
}
