use std::ffi::OsString;

pub(super) fn reject(command: &mut clap::Command, args: &[OsString]) -> Result<(), clap::Error> {
    // A retired command can otherwise become a prompt, even in `cloud exec work`.
    // Let clap distinguish root prompts from option values and subcommand arguments.
    for (index, arg) in args
        .iter()
        .enumerate()
        .skip(1)
        .take_while(|(_, arg)| *arg != "--")
    {
        if let Some(name @ ("cloud" | "cloud-tasks" | "apply" | "a")) = arg.to_str()
            && let Ok(prefix) = command.clone().try_get_matches_from(&args[..=index])
            && prefix.subcommand().is_none()
            && prefix
                .get_one::<String>("prompt")
                .is_some_and(|prompt| prompt == name)
        {
            return Err(command.error(
                clap::error::ErrorKind::InvalidSubcommand,
                format!("unrecognized subcommand '{name}'"),
            ));
        }
    }
    Ok(())
}
