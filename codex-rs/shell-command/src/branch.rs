//! [ag] Identify the local repository for a single push, merge or pull request.

use crate::bash;
use std::path::PathBuf;

#[cfg(test)]
mod tests;

pub fn repository(command: &[String], mut cwd: PathBuf) -> Option<PathBuf> {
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
