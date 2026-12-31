//! [ag] Record the local branch once, before saving a successful command.
use super::TurnContext;
use codex_protocol::items::TurnItem;
use codex_shell_command::branch::repository;

pub(super) async fn capture(turn: &TurnContext, item: &mut TurnItem) {
    let TurnItem::CommandExecution(command) = item else {
        return;
    };
    if command.exit_code != Some(0)
        || !command
            .command
            .iter()
            .any(|s| s.contains("merge") || s.contains("push") || s.contains("create"))
    {
        return;
    }
    let environments = turn.initial_environments.refresh_readiness();
    let environment = match command.executor_environment_id.as_deref() {
        Some(id) => environments.get(id).and_then(|state| state.resolved()),
        None if environments.registrations().len() == 1 => environments.turn_environments().next(),
        None => None,
    };
    if environment.is_none_or(|env| env.environment().is_remote()) {
        return;
    }
    let Ok(cwd) = command.cwd.to_abs_path() else {
        return;
    };
    if let Some(path) = repository(&command.command, cwd.to_path_buf()) {
        command.git_branch = codex_git_utils::current_branch_name(&path).await;
    }
}
