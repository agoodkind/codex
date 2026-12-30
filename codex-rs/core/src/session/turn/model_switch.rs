//! [ag] Rebuild the connection and check the new context limit after the previous tools finish.

use super::*;
use crate::session::context_window::context_window_token_status;

// [ag] Only the selected provider can summarize history after a live switch.
pub(super) async fn prepare_request(
    sess: &Arc<Session>,
    turn: &Arc<TurnContext>,
    client: &mut ModelClientSession,
    cancellation: &CancellationToken,
) -> CodexResult<()> {
    client.discard_websocket_continuation("model_switch");
    *client = turn.model_client.new_session();
    turn.turn_metadata_state.sampling.mark_unknown();
    if !sess.allows_auto_compaction() {
        return Ok(());
    }
    let status = context_window_token_status(sess, turn).await;
    if status.token_limit_reached && !turn.generation.replaced.is_cancelled() {
        let step = sess
            .capture_step_context(Arc::clone(turn), cancellation)
            .await?;
        run_auto_compact(
            sess,
            Arc::clone(&step),
            step,
            client,
            CompactionReason::ContextLimit,
            CompactionPhase::MidTurn,
            None,
            CompactionFallback::Foreground,
        )
        .await?;
    }
    Ok(())
}
