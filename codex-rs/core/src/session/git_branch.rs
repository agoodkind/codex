//! [ag] Record the local branch once, before saving a successful command.
use super::TurnContext;
use codex_protocol::items::TurnItem;
use codex_shell_command::bash;
use std::path::PathBuf;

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

fn repository(command: &[String], mut cwd: PathBuf) -> Option<PathBuf> {
    // A later command in a script can switch branches or change directories.
    let commands;
    let args = if let Some((_, script)) = bash::extract_bash_command(command) {
        let tree = bash::try_parse_shell(script)?;
        commands = bash::try_parse_word_only_commands_sequence(&tree, script)?;
        let [args] = commands.as_slice() else {
            return None;
        };
        args.as_slice()
    } else {
        command
    };
    let (program, mut args) = args.split_first()?;
    match program.rsplit('/').next()? {
        "git" => {
            while let Some((arg, rest)) = args.split_first() {
                args = rest;
                match arg.as_str() {
                    "-C" => {
                        let (dir, rest) = args.split_first()?;
                        cwd.push(dir);
                        args = rest;
                    }
                    "-c" => args = args.get(1..)?,
                    "-P" | "--no-pager" | "--no-optional-locks" => {}
                    "merge" | "push" => return Some(cwd),
                    flag if flag.starts_with("-C") => cwd.push(&flag[2..]),
                    flag if flag.starts_with("-c") => {}
                    _ => return None,
                }
            }
            None
        }
        "gh" if matches!(args, [pr, create, ..] if pr == "pr" && create == "create") => Some(cwd),
        _ => None,
    }
}
