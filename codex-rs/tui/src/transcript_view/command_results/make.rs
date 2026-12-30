//! [ag] Summarize Make from the original arguments, including while the command runs.
use super::Kind;
use super::Outcome;
use super::builds;
use super::tools::identifier;
use crate::exec_cell::ExecCall;
use codex_shell_command::bash;
use std::path::PathBuf;

pub(in crate::transcript_view) fn running(call: &ExecCall) -> Option<Outcome> {
    if call.is_user_shell_command()
        || call.duration.is_some()
        || !call.command.iter().any(|s| s.contains("make"))
    {
        return None;
    }
    let parsed;
    let args = if let Some((_, script)) = bash::extract_bash_command(&call.command) {
        let tree = bash::try_parse_shell(script)?;
        if tree.root_node().named_child_count() != 1
            || tree.root_node().named_child(0)?.kind() != "command"
        {
            return None;
        }
        parsed = bash::try_parse_word_only_commands_sequence(&tree, script)?;
        let [args] = parsed.as_slice() else {
            return None;
        };
        args
    } else {
        &call.command
    };
    let (program, args) = args.split_first()?;
    if program.rsplit(['/', '\\']).next()?.trim_end_matches(".exe") != "make" {
        return None;
    }
    summary(&args.iter().map(String::as_str).collect::<Vec<_>>(), None)
}

pub(super) fn summary(args: &[&str], completed: Option<(&str, i32)>) -> Option<Outcome> {
    let mut targets = vec!["make"];
    let mut directory = PathBuf::new();
    let mut preview = false;
    let mut options = true;
    let mut args = args.iter().copied().peekable();
    while let Some(word) = args.next() {
        if options && word.starts_with('-') {
            match word {
                "--" => options = false,
                "-C" | "--directory" => directory.push(args.next()?),
                "-f" | "--file" | "--makefile" | "-I" | "--include-dir" | "-W" | "--what-if"
                | "-o" | "--old-file" | "-E" | "--eval" => {
                    args.next()?;
                }
                "-n" | "--dry-run" | "--just-print" | "--recon" => preview = true,
                "-j" | "--jobs" | "-l" | "--load-average" => {
                    args.next_if(|n| n.parse::<f64>().is_ok());
                }
                "--silent"
                | "--no-print-directory"
                | "--print-directory"
                | "--keep-going"
                | "--always-make"
                | "--no-builtin-rules"
                | "--no-builtin-variables" => {}
                flag if flag.starts_with("-C") => directory.push(&flag[2..]),
                flag if flag.starts_with("--directory=") => {
                    directory.push(flag.strip_prefix("--directory=")?)
                }
                flag if [
                    "--jobs=",
                    "--file=",
                    "--makefile=",
                    "--include-dir=",
                    "--load-average=",
                    "--output-sync=",
                    "-f",
                    "-I",
                ]
                .iter()
                .any(|prefix| flag.starts_with(prefix)) => {}
                flag if flag.starts_with("-j") && flag[2..].parse::<usize>().is_ok() => {}
                flag if flag[1..].chars().all(|c| "BiknrsSRw".contains(c)) => {
                    preview |= flag.contains('n')
                }
                _ => return None,
            }
        } else if !word.contains('=') {
            if !identifier(word) {
                return None;
            }
            targets.push(word);
        }
    }
    let failed = completed.is_some_and(|(_, exit)| exit != 0);
    let counts = completed
        .filter(|_| {
            !preview
                && targets
                    .iter()
                    .any(|s| matches!(*s, "test" | "tests" | "check"))
        })
        .and_then(|(output, _)| {
            ["cargo", "pytest", "swift", "npm", "go"]
                .into_iter()
                .find_map(|runner| builds::tests(runner, &[], output))
        });
    let verb = match (completed, preview, failed || counts.is_some()) {
        (None, true, _) => "previewing",
        (None, false, _) => "running",
        (Some(_), _, true) => "",
        (Some(_), true, _) => "previewed",
        (Some(_), false, _) => "completed",
    };
    let mut outcome = Outcome::new(Kind::Build, verb).name(&targets.join(" "));
    if failed && counts.is_none() {
        outcome = outcome.text(if preview {
            " preview failed"
        } else {
            " failed"
        });
    }
    if !directory.as_os_str().is_empty() {
        outcome = outcome.text(" in ").directory(directory.to_str()?);
    }
    if let Some(counts) = counts {
        outcome = outcome.text(" ").text(counts.verb).text(" ");
        outcome.parts.extend(counts.parts);
        if failed {
            outcome = outcome.text(", command failed");
        }
    }
    if let Some((_, exit)) = completed
        && exit != 0
    {
        outcome = outcome.text(" (exit ").name(&exit.to_string()).text(")");
    }
    Some(outcome)
}
