//! Holds the current speculative request, polled at checkpoints or awaited when compaction is due.
//! Discarded requests still charge completed usage; session shutdown cancels remaining network work.
//! Snapshot capture and launch registration hold session state; prompt preparation does not.

use codex_login::AuthOwner;
use std::sync::Arc;

use crate::compact_remote_v2::BackgroundCompactionCandidate;
use crate::compact_remote_v2::capture_background_input;
use crate::compact_remote_v2::run_background_compaction;
use crate::context::world_state::WorldState;
use crate::session::context_window::ContextWindowTokenStatus;
use crate::session::session::Session;
use crate::session::step_context::StepContext;
use crate::session::turn_context::TurnContext;
use codex_analytics::CompactionPhase;
use codex_features::Feature;
use codex_model_provider::RemoteCompactionSupport;
use codex_otel::auth_storage::AuthStorageOriginator;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tracing::debug;

#[derive(PartialEq, Eq)]
struct CompactionAttempt {
    history_version: u64,
    model_slug: String,
    compaction_hash: Option<String>,
    auth_owner: Option<AuthOwner>,
}

#[derive(Default)]
pub(crate) struct AsyncCompactionState {
    last_attempt: Option<CompactionAttempt>,
    // Keep prepared request state off the turn stack while checkpoints await adoption.
    result: Option<oneshot::Receiver<Box<BackgroundCompactionCandidate>>>,
    tasks: TaskTracker,
    shutdown_cancellation: CancellationToken,
}

// [ag] A background compaction can still stream while the foreground model waits.
pub(super) async fn running(sess: &Session) -> bool {
    !sess.state.lock().await.async_compaction.tasks.is_empty()
}

pub(super) fn enabled(sess: &Session, turn_context: &TurnContext) -> bool {
    let features = &turn_context.config.features;
    features.enabled(Feature::AsyncCompaction)
        && sess.allows_auto_compaction()
        && !(features.enabled(Feature::AsyncCompactionRootOnly)
            && turn_context.session_source.is_non_root_agent())
        && !features.enabled(Feature::TokenBudget)
        && matches!(
            turn_context.provider.capabilities().remote_compaction,
            RemoteCompactionSupport::V2
        )
}

pub(super) async fn maybe_start(
    sess: &Arc<Session>,
    step_context: &Arc<StepContext>,
    world_state: &Arc<WorldState>,
    phase: CompactionPhase,
    turn_cancellation: &CancellationToken,
    token_status: &ContextWindowTokenStatus,
    (turn_state, auth_owner): (Option<String>, Option<AuthOwner>),
) {
    let turn_context = &step_context.turn;
    // Let the foreground establish the backend's model pin before starting a parallel request.
    if matches!(phase, CompactionPhase::PreTurn) && turn_state.is_none() {
        return;
    }
    if !enabled(sess, turn_context)
        || sess.work_budget().is_exhausted()
        || token_status.token_limit_reached
        || (matches!(phase, CompactionPhase::PostTurn)
            && token_status.turn_end_compaction_threshold_reached)
        || step_context
            .settings
            .model_info
            .resolved_context_window()
            .is_none_or(|limit| {
                i128::from(token_status.active_context_tokens) * 100
                    < i128::from(limit)
                        * i128::from(turn_context.config.async_compaction_threshold_percent)
            })
    {
        return;
    }

    let base_instructions = sess.get_prompt_base_instructions().await;
    let (prepared_input, tasks, shutdown_cancellation, launch, send) = {
        let mut state = sess.state.lock().await;
        let model_info = &step_context.settings.model_info;
        let attempt = CompactionAttempt {
            history_version: state.history.history_version(),
            model_slug: model_info.slug.clone(),
            compaction_hash: model_info.comp_hash.clone(),
            auth_owner: auth_owner.clone(),
        };
        // Stop blocks new launches; already-running compaction remains session-owned.
        if turn_cancellation.is_cancelled()
            || state.shutting_down
            || state.async_compaction.last_attempt.as_ref() == Some(&attempt)
            || state.history.annotated_items().is_empty()
            || sess.services.model_client.auth_owner() != auth_owner
        {
            return;
        }

        // Capture the arguments now; the async preparation body runs after the lock is released.
        let prepared_input = capture_background_input(
            sess,
            step_context,
            state.history.clone(),
            base_instructions,
            turn_state,
            auth_owner,
            sess.current_window_from_state(&state),
        );
        let tasks = state.async_compaction.tasks.clone();
        let shutdown_cancellation = state.async_compaction.shutdown_cancellation.clone();
        // Register before unlocking so shutdown cannot finish between capture and spawning.
        let launch = tasks.token();
        state.async_compaction.last_attempt = Some(attempt);
        let (send, result) = oneshot::channel();
        state.async_compaction.result = Some(result);
        (prepared_input, tasks, shutdown_cancellation, launch, send)
    };

    // Prepare outside the lock on the foreground task so its step cannot advance before tool
    // attribution is captured. Keep normalization before attribution capture.
    let prepared_input = prepared_input.await;
    let task_session = Arc::clone(sess);
    let task_step = Arc::clone(step_context);
    let cutoff_world_state = Arc::clone(world_state);
    let storage_originator = AuthStorageOriginator::from_client_name(&turn_context.originator);
    let task = async move {
        match run_background_compaction(
            &task_session,
            task_step,
            cutoff_world_state,
            phase,
            prepared_input,
            &shutdown_cancellation,
        )
        .await
        {
            Ok(candidate) => {
                let _ = send.send(Box::new(candidate));
            }
            Err(error) => {
                debug!(%error, "discarding unsuccessful background compaction");
            }
        }
    };
    tasks.spawn(storage_originator.scope(task));
    drop(launch);
}

pub(super) async fn take_ready(
    sess: &Session,
    turn_context: &TurnContext,
) -> Option<Box<BackgroundCompactionCandidate>> {
    if !enabled(sess, turn_context) {
        return None;
    }
    let mut state = sess.state.lock().await;
    let mut result = state.async_compaction.result.take()?;
    let candidate = match result.try_recv() {
        Ok(candidate) => candidate,
        Err(oneshot::error::TryRecvError::Empty) => {
            state.async_compaction.result = Some(result);
            return None;
        }
        // try_recv consumes a closed receiver; awaiting it later would panic.
        Err(oneshot::error::TryRecvError::Closed) => return None,
    };
    (candidate.prefix.generation == state.history.history_version()).then_some(candidate)
}

pub(crate) async fn wait_for_pending(
    sess: &Session,
    step_context: &StepContext,
) -> Option<Box<BackgroundCompactionCandidate>> {
    if !enabled(sess, &step_context.turn) {
        return None;
    }
    let result = {
        let mut state = sess.state.lock().await;
        let result = state.async_compaction.result.take()?;
        let model = &step_context.settings.model_info;
        let attempt = state.async_compaction.last_attempt.as_ref()?;
        if attempt.history_version != state.history.history_version()
            || attempt.model_slug != model.slug
            || attempt.compaction_hash != model.comp_hash
            || attempt.auth_owner != sess.services.model_client.auth_owner()
        {
            return None;
        }
        result
    };
    // Release session state while the request finishes and charges its usage.
    result.await.ok()
}

pub(crate) async fn shutdown_cancellation(sess: &Session) -> CancellationToken {
    sess.state
        .lock()
        .await
        .async_compaction
        .shutdown_cancellation
        .clone()
}

pub(super) async fn shutdown(sess: &Session) {
    let tasks = {
        let mut state = sess.state.lock().await;
        let async_compaction = &mut state.async_compaction;
        async_compaction.result = None;
        async_compaction.tasks.close();
        async_compaction.shutdown_cancellation.cancel();
        async_compaction.tasks.clone()
    };
    // Drain completed usage charging before shutdown finishes.
    tasks.wait().await;
}

/// Test barrier: callers must gate foreground work so it cannot launch another attempt.
pub(crate) async fn wait_for_background_compaction_for_test(sess: &Session) {
    let tasks = sess.state.lock().await.async_compaction.tasks.clone();
    // Closing only enables waiting; it neither cancels tasks nor prevents future launches.
    tasks.close();
    tasks.wait().await;
}

// [ag] A recovered regular turn must finish its pending summary before sampling again.
#[cfg(unix)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct CompactionCheckpoint {
    pub(crate) item: String,
    thread: codex_protocol::ThreadId,
    model: String,
    compaction_hash: Option<String>,
    prefix: [u8; 20],
    account: Option<(String, Option<String>)>,
    ticket: crate::unified_exec::host::response::Ticket,
}

#[cfg(unix)]
impl CompactionCheckpoint {
    pub(super) fn bind_to_turn(
        sess: &Session,
        turn: &TurnContext,
    ) -> codex_protocol::error::Result<()> {
        let Some(saved) = sess.services.thread_extension_data.remove::<Self>() else {
            return Ok(());
        };
        if saved.ticket.turn != turn.sub_id
            || saved.thread != sess.thread_id()
            || !sess.allows_auto_compaction()
            || !matches!(
                turn.provider.capabilities().remote_compaction,
                RemoteCompactionSupport::V2
            )
            || turn.config.features.enabled(Feature::TokenBudget)
        {
            return Err(codex_protocol::error::CodexErr::Fatal(
                "The recovered turn cannot resume its compaction".into(),
            ));
        }
        turn.extension_data.insert_arc(saved);
        Ok(())
    }
}

#[cfg(unix)]
struct PausedCompaction {
    saved: CompactionCheckpoint,
    worker: Arc<crate::unified_exec::host::response::Sampling>,
}

#[cfg(unix)]
impl crate::CodexThread {
    pub async fn active_compaction_snapshot(&self, turn: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let Some(paused) = self
            .current_turn_extension_data::<PausedCompaction>(turn)
            .await
        else {
            return Ok(None);
        };
        use std::sync::atomic::Ordering;
        let saved = &paused.saved;
        anyhow::ensure!(
            paused.worker.detached.load(Ordering::Acquire)
                && paused.worker.resumable.load(Ordering::Acquire)
                && saved.ticket.turn == turn
                && saved.thread == self.session.thread_id(),
            "Compaction owner changed"
        );
        Ok(Some(serde_json::to_vec(saved)?))
    }

    pub async fn restore_compaction_snapshot(
        &self,
        turn: &str,
        bytes: &[u8],
    ) -> anyhow::Result<()> {
        let saved: CompactionCheckpoint = serde_json::from_slice(bytes)?;
        anyhow::ensure!(
            saved.ticket.turn == turn && saved.thread == self.session.thread_id(),
            "Compaction belongs to another turn"
        );
        let sampling = crate::unified_exec::host::response::Sampling::restore(saved.ticket.clone());
        sampling
            .register(&self.config().await.application_network_policy)
            .await?;
        anyhow::ensure!(
            self.thread_extension_data()
                .insert_if(saved, |old| old.is_none()),
            "Duplicate compaction worker"
        );
        Ok(())
    }
}

#[cfg(unix)]
pub(crate) struct Foreground {
    worker: Arc<crate::unified_exec::host::response::Sampling>,
    item: String,
    original: Option<Arc<CompactionCheckpoint>>,
    owner: Option<AuthOwner>,
}

#[cfg(unix)]
tokio::task_local! {
    pub(crate) static FOREGROUND: Foreground;
}

#[cfg(unix)]
impl Foreground {
    pub(crate) fn resuming() -> bool {
        FOREGROUND
            .try_with(|pending| pending.original.is_some())
            .unwrap_or(false)
    }

    pub(crate) fn new(
        item: String,
        original: Option<Arc<CompactionCheckpoint>>,
        owner: Option<AuthOwner>,
    ) -> Self {
        use crate::unified_exec::host::response::Sampling;
        let worker = original.as_ref().map_or_else(Sampling::default, |saved| {
            Sampling::restore(saved.ticket.clone())
        });
        worker
            .managed
            .store(true, std::sync::atomic::Ordering::Release);
        Self {
            worker: Arc::new(worker),
            item,
            original,
            owner,
        }
    }

    pub(crate) async fn send<T>(
        sess: &Session,
        turn: &TurnContext,
        prompt: &crate::Prompt,
        open: impl Future<Output = codex_protocol::error::Result<T>>,
    ) -> codex_protocol::error::Result<T> {
        use crate::unified_exec::host::response::ACTIVE;
        use codex_protocol::error::CodexErr;
        let Ok((worker, original)) =
            FOREGROUND.try_with(|pending| (Arc::clone(&pending.worker), pending.original.clone()))
        else {
            return open.await;
        };
        if let Some(saved) = original {
            let model = turn.model_info();
            if saved.ticket.turn != turn.sub_id
                || saved.thread != sess.thread_id()
                || saved.model != model.slug
                || saved.compaction_hash != model.comp_hash
                || Some(saved.prefix) != prefix(prompt)
                || Some(&saved.account) != account(sess).as_ref()
            {
                return Err(CodexErr::Fatal(
                    "The original compaction input, model or account changed".into(),
                ));
            }
        }
        ACTIVE.scope(worker, open).await
    }

    pub(crate) async fn collect<T>(
        sess: &Session,
        turn: &TurnContext,
        prompt: &crate::Prompt,
        cancellation: &CancellationToken,
        collect: impl Future<Output = codex_protocol::error::Result<T>>,
    ) -> codex_protocol::error::Result<T> {
        use crate::unified_exec::host::response::Wake;
        use std::sync::atomic::Ordering;
        let Ok(worker) = FOREGROUND.try_with(|pending| Arc::clone(&pending.worker)) else {
            return collect.await;
        };
        if !worker.resumable.load(Ordering::Acquire) {
            return collect.await;
        }
        let wake = turn.extension_data.get_or_init(Wake::default);
        tokio::pin!(collect);
        loop {
            tokio::select! {
                biased;
                result = &mut collect => return result,
                () = wake.0.notified() => {}
            }
            if !super::turn_suspension::stream_pause_requested(turn) {
                continue;
            }
            if !FOREGROUND.with(|pending| pending.owner == sess.services.model_client.auth_owner())
            {
                return collect.await;
            }
            let Some(_guard) = worker.reserve_pause() else {
                return collect.await;
            };
            let Some(ticket) = worker.snapshot() else {
                drop(_guard);
                return collect.await;
            };
            let (Some(account), Some(prefix)) = (account(sess), prefix(prompt)) else {
                drop(_guard);
                return collect.await;
            };
            let checkpoint = CompactionCheckpoint {
                ticket,
                item: FOREGROUND.with(|pending| pending.item.clone()),
                thread: sess.thread_id(),
                model: turn.model_info().slug.clone(),
                compaction_hash: turn.model_info().comp_hash.clone(),
                prefix,
                account,
            };
            turn.extension_data.insert(PausedCompaction {
                saved: checkpoint,
                worker: Arc::clone(&worker),
            });
            worker.detached.store(true, Ordering::Release);
            if super::turn_suspension::pause_for_update(turn, cancellation).await {
                return Err(codex_protocol::error::CodexErr::TurnAborted);
            }
            worker.detached.store(false, Ordering::Release);
            turn.extension_data.remove::<PausedCompaction>();
        }
    }
}

#[cfg(unix)]
fn prefix(prompt: &crate::Prompt) -> Option<[u8; 20]> {
    use sha1::Digest;
    let mut bytes = sha1::Sha1::new();
    serde_json::to_writer(&mut bytes, &prompt.input).ok()?;
    Some(bytes.finalize().into())
}

#[cfg(unix)]
fn account(sess: &Session) -> Option<Option<(String, Option<String>)>> {
    let Some(manager) = sess.services.model_client.auth_manager() else {
        return Some(None);
    };
    let auth = manager.auth_cached()?;
    Some(Some((auth.get_account_id()?, auth.get_chatgpt_user_id())))
}

#[cfg(test)]
#[path = "async_compaction_tests.rs"]
mod tests;
