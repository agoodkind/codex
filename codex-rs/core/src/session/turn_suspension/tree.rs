//! [ag] Pause the entire local tree before any member gives up its writer.

use super::CommittedUpdate;
use super::PendingQuestion;
use super::UpdatePause;
use super::has_other_work;
use crate::CodexThread;
use crate::SuspendedAgentTree;
use crate::ThreadManager;
use crate::agent::control::AgentTreeShutdownState;
use crate::session::InputQueueActivity;
use codex_protocol::ThreadId;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
use codex_protocol::protocol::MultiAgentVersion;
use codex_protocol::turn_input::SuspendTurnOutcome;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct Member {
    thread: Arc<CodexThread>,
    pause: Option<UpdatePause>,
}

impl Member {
    fn command(&self) -> Option<&PendingQuestion> {
        self.pause
            .as_ref()?
            .question
            .as_ref()
            .filter(|q| matches!(q.action, super::question::PendingAction::Command { .. }))
    }
    async fn prepare(
        thread: Arc<CodexThread>,
        cancel: &CancellationToken,
        questions: bool,
    ) -> Option<Self> {
        if thread.has_shutdown_status()
            || thread.session.is_hosted_worker()
            || (thread.session.live_thread().is_none() && !thread.config_snapshot().await.ephemeral)
        {
            return None;
        }
        let pause = if thread.has_active_turn().await {
            if thread.session_source().is_non_root_agent()
                && !matches!(
                    thread.session_source(),
                    codex_protocol::protocol::SessionSource::SubAgent(
                        codex_protocol::protocol::SubAgentSource::ThreadSpawn { .. }
                    )
                )
            {
                return None;
            }
            let (id, _, _) = thread.interrupted_turn().await?;
            match thread
                .request_update_pause(&id, cancel, questions, true)
                .await
            {
                Ok(pause) => Some(pause),
                Err(SuspendTurnOutcome::NotActive) if !thread.has_active_turn().await => None,
                Err(_) => return None,
            }
        } else {
            None
        };
        Some(Self { thread, pause })
    }

    async fn ready(&self) -> CodexResult<bool> {
        let session = &self.thread.session;
        #[cfg(unix)]
        let busy_voice = session.conversation.reserve_tree_voice().is_none();
        #[cfg(not(unix))]
        let busy_voice = session.conversation.reserve_idle_voice().is_none();
        if busy_voice || has_other_work(session, self.command().is_some()).await {
            return Ok(false);
        }
        let commands = &session.services.unified_exec_manager;
        if !commands.begin_command_transfer().await {
            return Ok(false);
        }
        let Some(writer) = session.live_thread() else {
            self.thread.begin_ephemeral_capture();
            return Ok(true);
        };
        writer.flush().await.map_err(|error| {
            CodexErr::Fatal(format!(
                "Cannot save the agent tree before a server update: {error}"
            ))
        })?;
        Ok(true)
    }
}

impl ThreadManager {
    /// [ag] Wait for each running model step and its tools, then reserve every
    /// client route together. A refusal leaves all turns on the original host.
    /// The caller releases its reservations if the final checks decline.
    pub async fn suspend_agent_tree_for_update(
        &self,
        root: &Arc<CodexThread>,
        cancel: &CancellationToken,
        can_release: impl AsyncFnOnce(Vec<ThreadId>) -> bool + Send,
    ) -> CodexResult<Option<SuspendedAgentTree>> {
        self.suspend_agent_tree_with_questions(root, cancel, false, async |members| {
            can_release(members.into_iter().map(|(id, _)| id).collect()).await
        })
        .await
    }

    /// [ag] Allow one waiting question only when the host can transfer its callback.
    pub async fn suspend_agent_tree_with_questions(
        &self,
        root: &Arc<CodexThread>,
        cancel: &CancellationToken,
        questions: bool,
        can_release: impl AsyncFnOnce(Vec<(ThreadId, Option<PendingQuestion>)>) -> bool + Send,
    ) -> CodexResult<Option<SuspendedAgentTree>> {
        self.check_local_agent_root(root).await?;
        let mut waits = root
            .session
            .services
            .local_agent_runtime
            .watch_agent_waits();
        tokio::select! {
            () = cancel.cancelled() => return Ok(None),
            () = async {
                let _ = waits.wait_for(|count| *count == 0).await;
            } => {}
        }
        let tree = root.agent_tree_id();
        let mut created = self.subscribe_thread_created();
        let mut pending = FuturesUnordered::new();
        for id in self.list_thread_ids().await {
            if let Ok(thread) = self.get_thread(id).await
                && thread.agent_tree_id() == tree
            {
                pending.push(Member::prepare(thread, cancel, questions));
            }
        }
        let mut members = Vec::new();
        let mut activity = FuturesUnordered::new();
        while !pending.is_empty() {
            tokio::select! {
                () = cancel.cancelled() => return Ok(None),
                // A wait needs other agents to run. A steer needs its original turn.
                () = async {
                    let _ = waits.wait_for(|count| *count > 0).await;
                } => return Ok(None),
                Some(()) = activity.next(), if !activity.is_empty() => return Ok(None),
                event = created.recv() => {
                    let Ok(id) = event else {
                        return Ok(None);
                    };
                    if self.get_thread(id).await.is_ok_and(|thread| thread.agent_tree_id() == tree) {
                        return Ok(None);
                    }
                }
                Some(member) = pending.next() => {
                    let Some(member) = member else {
                        return Ok(None);
                    };
                    if let Some(pause) = &member.pause {
                        let (mut changes, pending) = crate::thread_input::subscribe_input_activity(
                            &member.thread.session, &pause.turn_id,
                        ).await;
                        if pending == Some(InputQueueActivity::Steer) {
                            return Ok(None);
                        }
                        activity.push(async move {
                            while changes.changed().await.is_ok() {
                                if *changes.borrow_and_update() == InputQueueActivity::Steer {
                                    break;
                                }
                            }
                        });
                    }
                    members.push(member);
                }
            }
        }
        if !members
            .iter()
            .any(|member| Arc::ptr_eq(&member.thread, root))
        {
            return Ok(None);
        }
        if members.iter().any(|member| {
            member.thread.session.live_thread().is_some() != root.session.live_thread().is_some()
        }) {
            return Ok(None);
        }
        let mut ids = Vec::with_capacity(members.len());
        for member in &members {
            if !member.ready().await? {
                return Ok(None);
            }
            ids.push((
                member.thread.session.thread_id,
                member
                    .pause
                    .as_ref()
                    .and_then(|pause| pause.question.clone()),
            ));
        }
        if cancel.is_cancelled() || !can_release(ids).await || cancel.is_cancelled() {
            return Ok(None);
        }

        // No session can accept new mail or unload while we compare the
        // registered objects and commit the suspension.
        let mut guards = Vec::with_capacity(members.len());
        for member in &members {
            let Ok(guard) = Arc::clone(&member.thread.residency_gate).try_write_owned() else {
                return Ok(None);
            };
            guards.push(guard);
            if !self
                .get_thread(member.thread.session.thread_id)
                .await
                .is_ok_and(|current| Arc::ptr_eq(&current, &member.thread))
            {
                return Ok(None);
            }
        }
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let Some(shutdown) = commit(root, &mut members)? else {
            return Ok(None);
        };
        drop(guards);
        shutdown.suspended_tree().await.map(Some)
    }
}

// Do not await between the final turn checks and closing admission. A busy
// session or a concurrently published result causes a fresh attempt.
fn commit(
    root: &CodexThread,
    members: &mut [Member],
) -> CodexResult<Option<Arc<AgentTreeShutdownState>>> {
    let mut voices = Vec::with_capacity(members.len());
    let mut stores = Vec::with_capacity(members.len());
    let mut active = Vec::with_capacity(members.len());
    let mut waiting_children = Vec::new();
    let mut queues = Vec::with_capacity(members.len());
    let mut temporary = Vec::new();
    let mut pauses = Vec::with_capacity(members.len());
    for member in members.iter_mut() {
        let session = &member.thread.session;
        // [ag] A voice request can start after the first check while clients prepare.
        #[cfg(unix)]
        let Some(voice) = session.conversation.reserve_tree_voice() else {
            return Ok(None);
        };
        #[cfg(not(unix))]
        let Some(voice) = session.conversation.reserve_idle_voice() else {
            return Ok(None);
        };
        voices.push(voice);
        let Ok(turn) = session.active_turn.try_lock() else {
            return Ok(None);
        };
        if !member.thread.io.tx_sub.is_empty()
            || session.approval_publications.len() != usize::from(member.command().is_some())
            || session
                .services
                .unified_exec_manager
                .startup_publications
                .len()
                != usize::from(member.command().is_some())
            || if member
                .pause
                .as_ref()
                .is_some_and(|pause| pause.question.is_some())
            {
                !session.services.elicitations.tool_results.exactly_one()
                    || !session.services.elicitations.command_timeouts.exactly_one()
            } else {
                *session.subscribe_elicitation_pause_state().borrow()
            }
        {
            return Ok(None);
        }
        if session.live_thread().is_none()
            && !member
                .thread
                .has_ephemeral_capture(member.pause.as_ref().map(|pause| pause.turn_id.as_str()))
        {
            return Ok(None);
        }
        match (turn.as_ref(), member.pause.take()) {
            (None, None) => {}
            (Some(turn), Some(pause)) if pause.matches(turn) => {
                let Ok(state) = turn.turn_state.try_lock() else {
                    return Ok(None);
                };
                let ready = match &pause.question {
                    Some(question)
                        if matches!(
                            question.action,
                            super::question::PendingAction::Command { .. }
                        ) =>
                    {
                        state.can_suspend_command(&question.call_id, &question.turn_id)
                    }
                    _ => state.can_suspend_for_update(),
                };
                if !ready {
                    return Ok(None);
                }
                let Some(task) = &turn.task else {
                    return Ok(None);
                };
                if pause
                    .question
                    .as_ref()
                    .is_some_and(|question| !question.check_policy(session, &task.turn_context))
                {
                    return Ok(None);
                }
                pauses.push((Arc::clone(&task.turn_context), pause));
            }
            _ => return Ok(None),
        }
        let Some(store) = session
            .services
            .unified_exec_manager
            .reserve_completed_commands()
        else {
            return Ok(None);
        };
        stores.push(store);
        if member.thread.multi_agent_version() == Some(MultiAgentVersion::V1)
            && !crate::agent::status::is_final(&member.thread.io.agent_status.borrow())
        {
            waiting_children.push(session.thread_id);
        }
        if session.live_thread().is_none() {
            temporary.push(&member.thread);
        }
        queues.push(&session.input_queue);
        active.push(turn);
    }
    let runtime = &root.session.services.local_agent_runtime;
    if runtime
        .close_tree_for_update(
            active.len(),
            &waiting_children,
            root.session.live_thread().is_some(),
            || {
                let count = queues.iter().try_fold(0usize, |count, queue| {
                    Some(count + queue.queued_results_for_update()?)
                })?;
                Some(count)
            },
        )
        .is_err()
    {
        return Ok(None);
    }
    #[cfg(unix)]
    for (_, worker) in &voices {
        if let Some(worker) = worker {
            worker
                .transferred
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }
    for member in temporary {
        member.confirm_ephemeral_capture();
    }
    for mut store in stores {
        store.commit_transfer();
    }
    for (context, pause) in pauses {
        if pause.question.is_some() {
            super::question::mark_transferred(&context);
        }
        context
            .extension_data
            .insert(CommittedUpdate { _pause: pause });
    }
    runtime.request_suspension(root.session.thread_id).map(Some)
}
