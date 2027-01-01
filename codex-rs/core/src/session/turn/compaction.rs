//! [ag] Dispatch automatic compaction to the selected implementation.

use super::*;
use crate::compact::run_inline_auto_compact_task;
use crate::compact_remote_v2::run_inline_remote_auto_compact_task as run_inline_remote_auto_compact_task_v2;
use crate::tasks::emit_compact_metric;

/// The replacement context may use a different model than the compactor.
#[allow(clippy::too_many_arguments)]
#[instrument(
    level = "trace",
    skip_all,
    fields(reason = ?reason, phase = ?phase)
)]
pub(super) async fn run_auto_compact(
    sess: &Arc<Session>,
    step_context: Arc<StepContext>,
    replacement_step_context: Arc<StepContext>,
    client_session: &mut ModelClientSession,
    reason: CompactionReason,
    phase: CompactionPhase,
    candidate: Option<Box<BackgroundCompactionCandidate>>,
    fallback: CompactionFallback,
) -> CodexResult<bool> {
    let turn_context = &step_context.turn;
    if !sess.inline_compaction_allowed(turn_context)? {
        return Ok(false);
    }
    if matches!(phase, CompactionPhase::PreTurn)
        && crate::guardian::is_basic_session_source(&turn_context.session_source)
        && !crate::guardian::should_compact_guardian_input(sess)?
    {
        return Ok(false);
    }
    let world_state = Arc::new(
        sess.build_world_state_for_step(&replacement_step_context, /*new_window*/ true)
            .await?,
    );
    let _profile_guard = turn_context.turn_timing_state.begin_compaction();
    let _compaction_span = trace_span!(
        "codex.compaction",
        codex.turn.phase = "compaction",
        conversation.id = %sess.thread_id,
        turn.id = %turn_context.sub_id,
    );
    // The previous model can summarize, but the incoming turn decides whether to reset.
    if replacement_step_context
        .turn
        .config
        .features
        .enabled(Feature::TokenBudget)
    {
        // This reset has no provider send. Recheck after preparing its world state.
        if !sess.inline_compaction_allowed(turn_context)? {
            return Ok(false);
        }
        // Compaction is the reset request, so force a new context window
        // instead of consuming a pending `new_context` tool request.
        crate::compact_token_budget::run_inline_auto_compact_task(
            Arc::clone(sess),
            replacement_step_context,
            world_state,
        )
        .await?;
        return Ok(true);
    }

    match turn_context.provider.capabilities().remote_compaction {
        RemoteCompactionSupport::V2 => {
            let has_candidate = candidate.is_some();
            if !has_candidate {
                emit_compact_metric(
                    &sess.services.session_telemetry,
                    "remote_v2",
                    /*manual*/ false,
                );
            }
            let installed = run_inline_remote_auto_compact_task_v2(
                Arc::clone(sess),
                step_context,
                replacement_step_context,
                client_session,
                world_state,
                reason,
                phase,
                candidate,
                fallback,
            )
            .await?;
            if has_candidate && installed {
                emit_compact_metric(
                    &sess.services.session_telemetry,
                    "remote_v2",
                    /*manual*/ false,
                );
            }
            Ok(installed)
        }
        RemoteCompactionSupport::Unsupported => {
            emit_compact_metric(
                &sess.services.session_telemetry,
                "local",
                /*manual*/ false,
            );
            run_inline_auto_compact_task(
                Arc::clone(sess),
                step_context,
                replacement_step_context,
                world_state,
                reason,
                phase,
            )
            .await
        }
    }
}
