//! [ag] Suspends root turns and whole agent trees while the server updates.
//!
//! The parent module keeps OpenAI's suspension steps. This module checks whether an update
//! can suspend a turn, and it flushes and closes the turn's writer.

use crate::agent::control::AgentTreeShutdownState;
use crate::codex_thread::CodexThread;
use crate::session::session::Session;
use crate::session::turn_context::TurnContext;
use crate::state::ActiveTurn;
use crate::state::TaskKind;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::turn_input::SuspendTurnOutcome;
use codex_thread_store::LiveThread;
use codex_thread_store::ThreadStoreResult;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinError;
use tokio::task::JoinHandle;
use tokio::time::error::Elapsed;
use tokio_util::sync::CancellationToken;

pub(crate) mod command;
mod ephemeral;
pub(in crate::session) mod question;
use question::PendingQuestion;
mod tree;

// [ag] Each attempt owns one registration until its caller drops or commits the pause.
struct UpdateRequest {
    questions: bool,
    owner: std::sync::Weak<()>,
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
                .is_some_and(crate::session::SamplingInterrupt::is_requested)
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

pub(in crate::session) struct MissingToolResult;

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
            .submit_with_id(Box::new(crate::session::Submission {
                id: crate::session::new_submission_id(),
                op: crate::session::SubmissionOp::ShutdownIdleForUpdate { target, reply },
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
                    ready: Mutex::new(Some(ready)),
                },
                |old| old.is_none_or(|offer| offer.owner.upgrade().is_none()),
            ) {
                return Err(SuspendTurnOutcome::UnsupportedTask);
            }
            if questions {
                question::wake(context);
            }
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
            .request_update_pause(expected_turn_id, cancel, false)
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
            .submit_with_id(Box::new(crate::session::Submission {
                id: crate::session::new_submission_id(),
                op: crate::session::SubmissionOp::SuspendForUpdate { pause, reply },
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
    has_other_work(session, false).await || *session.subscribe_elicitation_pause_state().borrow()
}

async fn has_other_work(session: &Session, reviewing_command: bool) -> bool {
    session.conversation.running_state().await.is_some()
        || crate::session::async_compaction::running(session).await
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
pub(in crate::session) async fn close_idle_for_update(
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

// [ag] The session loop can still process steering, answers and interrupts
// while the model loop waits for a suspension decision.
pub(in crate::session) async fn pause_for_update(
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

/// An approved in-memory checkpoint can replace a durable writer.
pub(super) struct SuspensionWriter<'a>(Option<&'a LiveThread>);

impl<'a> SuspensionWriter<'a> {
    pub(super) fn new(session: &'a Session) -> Self {
        Self(session.live_thread())
    }

    pub(super) async fn flush(&self) -> ThreadStoreResult<()> {
        match self.0 {
            Some(writer) => writer.flush().await,
            None => Ok(()),
        }
    }

    pub(super) async fn shutdown(&self) -> ThreadStoreResult<()> {
        match self.0 {
            Some(writer) => writer.shutdown().await,
            None => Ok(()),
        }
    }
}

fn committed(context: &TurnContext) -> bool {
    context.extension_data.get::<CommittedUpdate>().is_some()
}

pub(super) async fn has_committed_update(session: &Session) -> bool {
    session
        .active_turn
        .lock()
        .await
        .as_ref()
        .and_then(|turn| turn.task.as_ref())
        .is_some_and(|task| committed(&task.turn_context))
}

/// Recovery needs the original input and a restorable local environment.
pub(super) async fn can_recover(session: &Session, update: Option<&UpdatePause>) -> bool {
    let Some(pause) = update else {
        return true;
    };
    session
        .interrupted_turn()
        .await
        .is_some_and(|(id, _, _)| id == pause.turn_id)
        && !has_background_work(session).await
        && !session
            .services
            .unified_exec_manager
            .has_uncollected_commands()
            .await
}

/// Close admission last. Every earlier refusal leaves the task runnable.
pub(super) async fn admit_suspension(
    session: &Session,
    active: &ActiveTurn,
    writer: &SuspensionWriter<'_>,
    update: Option<&UpdatePause>,
) -> CodexResult<bool> {
    let Some(task) = active.task.as_ref() else {
        return Ok(false);
    };
    let context = &task.turn_context;
    if writer.0.is_none() && !(context.config.ephemeral && committed(context)) {
        return Err(CodexErr::Fatal(
            "Cannot suspend a turn without a writer or temporary checkpoint".into(),
        ));
    }
    let Some(pause) = update else {
        return Ok(true);
    };
    Ok(pause.matches(active)
        && context.launch_environment.vars()
            == codex_protocol::launch_environment::EnvironmentSnapshot::current().vars()
        && session.approval_publications.is_empty()
        && active.turn_state.lock().await.can_suspend_for_update()
        && !session.input_queue.has_pending_mailbox_items().await
        && !*session.subscribe_elicitation_pause_state().borrow()
        && session.services.local_agent_runtime.close_for_root_update())
}

/// A paused task only needs to flush and exit. Never abort its final writes.
pub(super) async fn join_task(
    context: &TurnContext,
    update: Option<&UpdatePause>,
    limit: Duration,
    task: &mut JoinHandle<()>,
) -> CodexResult<Result<Result<(), JoinError>, Elapsed>> {
    if update.is_none() && !committed(context) {
        return Ok(tokio::time::timeout(limit, task).await);
    }
    task.await
        .map_err(|error| CodexErr::Fatal(format!("paused turn task failed to exit: {error}")))?;
    Ok(Ok(Ok(())))
}
