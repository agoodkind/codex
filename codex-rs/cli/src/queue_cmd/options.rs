use super::*;

/// Only inherited options need restrictions; queue owns its other arguments.
pub(super) fn restricted_options(command: &Command) -> impl Iterator<Item = &Arg> {
    command.get_arguments().filter(|arg| {
        !matches!(
            arg.get_long(),
            Some(
                "remote"
                    | "remote-auth-token-env"
                    | "config"
                    | "enable"
                    | "disable"
                    | "profile"
                    | "strict-config"
            )
        )
    })
}

pub(super) fn configure_help(command: Command) -> Command {
    let interactive = TuiCli::command();
    command.mut_args(|arg| {
        if arg.get_long() == Some("config") {
            arg.long_help(None).help("Deprecated. Override a legacy startup configuration key. Queued messages use the thread's model.")
        } else if !restricted_options(&interactive).any(|shared| shared.get_id() == arg.get_id()) {
            arg
        } else if arg.get_long() == Some("cd") {
            arg.help_heading("Local server options (without --remote)")
        } else {
            arg.hide(true)
        }
    })
}

/// Check both scopes before root flags such as `--approve-for-me` become config overrides.
pub(in super::super) fn validate_options(
    command: &Command,
    root: &ArgMatches,
) -> Result<(), clap::Error> {
    let Some(queue) = root.subcommand_matches("queue") else {
        return Ok(());
    };
    let remote = root
        .get_one::<String>("remote")
        .or_else(|| queue.get_one::<String>("remote"));
    let supplied = [root, queue].into_iter().flat_map(|scope| {
        scope
            .ids()
            .filter(|id| scope.value_source(id.as_str()) == Some(ValueSource::CommandLine))
    });
    for id in supplied {
        let Some(arg) = restricted_options(command).find(|arg| arg.get_id() == id) else {
            continue;
        };
        let message = match arg.get_long() {
            Some("cd") if remote.is_none() => continue,
            Some("cd") => "`codex queue` does not support `--cd` with `--remote`".to_string(),
            // These flags already have dedicated diagnostics in the CLI and session startup.
            Some("worktree" | "no-daemon") => continue,
            Some("model") => {
                "`codex queue` does not support `--model`; queued messages use the thread's model"
                    .to_string()
            }
            Some("image") => "`codex queue` does not support image attachments".to_string(),
            Some(name) => format!("`codex queue` does not support `--{name}`"),
            None => {
                "`codex queue` does not accept a positional prompt; use `--message`".to_string()
            }
        };
        return Err(clap::Error::raw(ErrorKind::ArgumentConflict, message));
    }
    Ok(())
}
