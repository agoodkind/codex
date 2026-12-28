//! [ag] Delays a recovered turn until the server update accepts its whole agent tree.

use crate::session::session::Session;
use crate::session::turn_context::RecoveryEnvironment;
use crate::session::turn_context::TurnContext;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(crate) struct WorkerCompletion(pub(crate) CancellationToken);

pub(super) fn track_completion(ctx: &TurnContext) -> tokio_util::sync::DropGuard {
    let done = CancellationToken::new();
    ctx.extension_data.insert(WorkerCompletion(done.clone()));
    done.drop_guard()
}

pub(super) fn take(ctx: &TurnContext) -> Option<Arc<RecoveryEnvironment>> {
    ctx.extension_data.remove::<RecoveryEnvironment>()
}

/// No model or tool may start before this function returns true.
pub(super) async fn admit(
    session: &Session,
    ctx: &Arc<TurnContext>,
    recovery: Option<Arc<RecoveryEnvironment>>,
    cancellation: &CancellationToken,
) -> bool {
    let Some(recovery) = recovery else {
        return true;
    };
    let mut decision = recovery.decision.clone();
    let committed = tokio::select! {
        result = decision.wait_for(|committed| *committed) => result.is_ok(),
        () = cancellation.cancelled() => false,
    };
    if committed {
        return true;
    }
    let mut active = session.active_turn.lock().await;
    if active
        .as_ref()
        .and_then(|turn| turn.running())
        .is_some_and(|task| Arc::ptr_eq(&task.turn_context, ctx))
        && let Some(task) = active
            .take()
            .and_then(|turn| turn.detach().map(|closing| closing.running))
    {
        task.cancellation_token.cancel();
        task.turn_context
            .turn_metadata_state
            .cancel_git_enrichment_task();
        drop(task.handle.detach());
    }
    false
}
