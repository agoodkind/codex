//! Run a terminal command before the agent reads its first input.

use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::UserShellCommandMode;
use super::execute_user_shell_command;
use crate::session::session::Session;
use crate::session::turn_context::TurnContext;

struct PendingShellCommand {
    command: String,
    timeout_ms: Option<u64>,
}

pub(crate) async fn start(
    session: &Arc<Session>,
    context: Arc<TurnContext>,
    command: String,
    timeout_ms: Option<u64>,
) {
    context.extension_data.insert(PendingShellCommand {
        command,
        timeout_ms,
    });
    session.spawn_agent_turn(context, Vec::new()).await;
}

pub(super) async fn prepare(
    session: &Arc<Session>,
    context: &Arc<TurnContext>,
    cancellation: &CancellationToken,
) -> bool {
    // Remove the command before execution so a resumed turn cannot repeat it.
    let Some(shell) = context.extension_data.remove::<PendingShellCommand>() else {
        return true;
    };
    let completed = execute_user_shell_command(
        Arc::clone(session),
        Arc::clone(context),
        shell.command.clone(),
        shell.timeout_ms,
        cancellation.child_token(),
        UserShellCommandMode::ActiveTurnAuxiliary,
    )
    .await;
    completed && !cancellation.is_cancelled()
}
