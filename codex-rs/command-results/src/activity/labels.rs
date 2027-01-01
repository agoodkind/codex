//! [ag] Choose a target from literal arguments without interpreting diagnostic output.
use super::super::Part;
use super::identifier;
use super::intent;
use super::invocation::Command;
use super::invocation::skip_options;
use super::option;
use super::shell;
use crate::Kind;
use crate::Outcome;

pub fn action_target(command: &[String]) -> Option<Outcome> {
    let parsed = shell::invocation(command)?;
    if parsed.filtered {
        return None;
    }
    let words = parsed.words.iter().map(String::as_str).collect::<Vec<_>>();
    let inner = Command::resolve(&words)?;
    let args = inner.args;
    let target = |verb, name: &str| Outcome::new(Kind::Attempt, verb).name(name);
    match (inner.program, args) {
        ("ssh", args) => {
            let (destination, remote) = skip_options(
                args,
                &["-p", "-o", "-i", "-J", "-F", "-l"],
                &["-T", "-t", "-q", "-n"],
            )?
            .split_first()?;
            let host = destination.rsplit('@').next()?;
            if !identifier(host) || !shell::displayable(host) {
                return None;
            }
            let verb = match remote {
                ["qm list"] | ["qm", "list"] => "list VMs on",
                _ => "connect to",
            };
            return Some(target(verb, host));
        }
        ("cargo", ["build" | "test" | "check", ..]) => {
            if let Some(package) = option(args, &["-p", "--package"])
                .filter(|p| identifier(p) && !p.starts_with('-') && shell::displayable(p))
            {
                let verb = match args[0] {
                    "build" => "build",
                    "test" => "test",
                    _ => "check",
                };
                return Some(target(verb, package));
            }
        }
        ("make", _) => {
            let mut result = crate::running_make(command)?;
            result.verb = if result.verb == "previewing" {
                "preview"
            } else {
                "run"
            };
            return Some(result);
        }
        ("ls" | "cat" | "head" | "tail", [flags @ .., path])
            if flags.iter().all(|s| s.starts_with('-'))
                && identifier(path)
                && !path.starts_with('-')
                && shell::displayable(path) =>
        {
            return Some(target(
                if inner.program == "ls" {
                    "list"
                } else {
                    "read"
                },
                path,
            ));
        }
        ("rg" | "grep", [flags @ .., query, path])
            if flags
                .iter()
                .all(|s| matches!(*s, "-n" | "-i" | "-F" | "-l" | "-o"))
                && !query.is_empty()
                && !query.starts_with('-')
                && shell::displayable(query)
                && shell::displayable(path) =>
        {
            let scope = parsed
                .pattern_directory
                .as_deref()
                .or_else(|| path.trim_end_matches('/').rsplit('/').next())?;
            if identifier(scope) {
                return Some(target("search for", query).text(" in ").name(scope));
            }
        }
        _ => {}
    }
    if words
        .iter()
        .any(|word| word.is_empty() || !shell::displayable(word))
    {
        return None;
    }
    let mut result = intent(&words)?;
    if result
        .parts
        .iter()
        .all(|part| !matches!(part, Part::Name(_) | Part::Directory(..) | Part::Link(..)))
        || matches!(result.parts.as_slice(),[Part::Text("run "),Part::Name(name)] if name==inner.program)
    {
        return None;
    }
    result.verb = "";
    Some(result)
}
