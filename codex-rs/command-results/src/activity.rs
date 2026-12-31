//! [ag] Describe command intent when the output lacks a more specific result.
use super::Kind;
use super::Outcome;
use super::bash;
use super::git_args;
use super::tools::identifier;
use super::tools::operands;
use super::tools::option;
mod failures;
mod git;
mod github;
mod invocation; // [ag] Identify operations inside command wrappers.
mod reports; // [ag] Interpret confirmed outcomes before attempted actions.
mod shell; // [ag] Read syntax hints only for display.
#[cfg(test)]
mod tests;

fn read(verb: &'static str) -> Outcome {
    Outcome::new(Kind::Inspection, verb)
}
fn change(verb: &'static str) -> Outcome {
    Outcome::new(Kind::Resource, verb)
}

fn words(script: &str) -> Option<Vec<String>> {
    let tree = bash::try_parse_shell(script)?;
    let root = tree.root_node();
    if root.named_child_count() != 1 || root.has_error() {
        return None;
    }
    let node = root.named_child(0)?;
    if node.kind() == "redirected_statement" {
        let command = node.child_by_field_name("body")?;
        let redirect = node.child_by_field_name("redirect")?;
        if node.named_child_count() != 2
            || redirect.kind() != "file_redirect"
            || redirect.named_child_count() != 1
            || redirect.named_child(0)?.kind() != "word"
            || !script.get(redirect.byte_range())?.starts_with('>')
        {
            return None;
        }
        return words(script.get(command.byte_range())?);
    }
    if node.kind() != "command" {
        return None;
    }
    let mut list = bash::try_parse_word_only_commands_sequence(&tree, script)?;
    (list.len() == 1).then(|| list.remove(0))
}

pub fn activity(command: &[String]) -> Option<Outcome> {
    parse(command, |argv| describe(argv, 0))
}

pub fn attempt(command: &[String], exit: i32, output: &str) -> Option<Outcome> {
    let previous = parse(command, |argv| failures::label(argv, exit, output));
    // Preserve specific results, including completed steps of a failed command.
    if previous.as_ref().is_some_and(|label| {
        !matches!(
            label.parts.as_slice(),
            [
                super::Part::Text("run "),
                super::Part::Name(_),
                super::Part::Text(" (exit "),
                _,
                _
            ] | [
                super::Part::Text("run "),
                super::Part::Name(_),
                super::Part::Text(" ("),
                super::Part::Text("tests failed"),
                ..
            ]
        )
    }) {
        return previous;
    }
    let improved = shell::summarize(command, exit, output);
    // An attempted operation must never replace a confirmed test failure.
    if previous
        .as_ref()
        .is_some_and(|op| op.parts.contains(&super::Part::Text("tests failed")))
        && improved.as_ref().is_some_and(|op| op.verb == "tried to")
    {
        return previous;
    }
    improved.or(previous)
}

fn intent(argv: &[&str]) -> Option<Outcome> {
    let (program, args) = argv.split_first()?;
    let program = program.rsplit('/').next()?;
    let mut result = Outcome::new(Kind::Attempt, "tried to");
    if let Some(specific) = failures::operation(program, args) {
        return Some(specific);
    }
    if let Some(action) = describe(argv, 0) {
        let (verb, rest) = action.verb.split_once(' ').unwrap_or((action.verb, ""));
        let base = match verb {
            "read" if matches!(action.parts.as_slice(), [_, super::Part::Text(" at "), ..]) => {
                "view"
            }
            "read" => "read",
            "viewed" => "view",
            "listed" => "list",
            "checked" => "check",
            "ran" => "run",
            "resolved" => "resolve",
            "staged" => "stage",
            "restored" => "restore",
            "fetched" => "fetch",
            "pruned" => "prune",
            "compared" => "compare",
            "sent" => "send",
            "closed" => "close",
            "created" => "create",
            "inspected" => "inspect",
            "counted" => "count",
            "searched" => "search",
            "copied" => "copy",
            "moved" => "move",
            "linked" => "link",
            "removed" => "remove",
            "filtered" => "filter",
            "looked" => "look",
            "processed" => "process",
            _ => return None,
        };
        result = result.text(base);
        if !rest.is_empty() {
            result = result.text(" ").text(rest)
        }
        if !action.parts.is_empty() {
            result = result.text(" ")
        }
        result.parts.extend(action.parts);
    } else {
        result = match (program, args) {
            ("gh", ["pr", "create", ..]) => result.text("create a pull request"),
            ("gh", ["pr", "edit", ..]) => result.text("edit a pull request"),
            ("gh", ["pr", "view", ..]) => result.text("view a pull request"),
            ("git", ["commit", ..]) => result.text("commit changes"),
            ("git", ["push", ..]) => result.text("push changes"),
            ("git", ["switch", name]) if identifier(name) => {
                result.text("switch to branch ").name(name)
            }
            ("git", ["worktree", "add", ..]) => result.text("create a worktree"),
            _ if identifier(program) => result.text("run ").name(program),
            _ => return None,
        };
    }
    Some(result)
}

fn parse<T>(command: &[String], build: impl FnOnce(&[&str]) -> Option<T>) -> Option<T> {
    let parsed;
    let argv = if let Some((_, script)) = bash::extract_bash_command(command) {
        parsed = words(script)?;
        &parsed
    } else if let [script] = command {
        parsed = words(script)?;
        &parsed
    } else {
        command
    };
    build(&argv.iter().map(String::as_str).collect::<Vec<_>>())
}

// An unqualified CLI read can establish the repository for a later local diff.
pub fn local_review(command: &[String]) -> bool {
    parse(command, |argv| {
        let [program, "pr", "view" | "diff" | "checks", args @ ..] = argv else {
            return None;
        };
        Some(
            program.rsplit('/').next() == Some("gh")
                && !args.iter().any(|arg| {
                    arg.starts_with("-R")
                        || arg.starts_with("--repo")
                        || arg.starts_with("--hostname")
                        || arg.contains("://")
                }),
        )
    })
    .unwrap_or(false)
}

// ListFiles can retain just the last component of a relative path.
pub fn listing(command: &[String], cwd: Option<&std::path::Path>) -> Option<Outcome> {
    let target = parse(command, |argv| {
        let (program, args) = argv.split_first()?;
        if program.rsplit('/').next()? != "ls" {
            return None;
        }
        let mut paths = Vec::new();
        let mut options = true;
        for &arg in args {
            if options && arg == "--" {
                options = false;
            } else if options && arg.starts_with('-') {
                if !arg[1..].chars().all(|c| "aAlhtrdFS1RG".contains(c)) {
                    return None;
                }
            } else if arg.contains(['*', '?', '[', '$', '~']) || arg.contains("://") {
                return None;
            } else {
                paths.push(arg);
            }
        }
        let path = match paths.as_slice() {
            [] => ".",
            [path] => path,
            [_, _, ..] => return targets(&paths, "path"),
        };
        let mut target = cwd;
        for part in std::path::Path::new(path).components() {
            match part {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => {
                    target = target.map(|dir| dir.parent().unwrap_or(dir))
                }
                _ => return None,
            }
        }
        match target {
            Some(dir) => Some(
                dir.file_name()
                    .unwrap_or(dir.as_os_str())
                    .to_str()?
                    .to_owned(),
            ),
            None => Some(path.to_owned()),
        }
    })?;
    Some(read("listed").name(&target.replace(char::is_control, " ")))
}

fn targets(paths: &[&str], noun: &str) -> Option<String> {
    let (first, rest) = paths.split_first()?;
    let name = first.trim_end_matches('/').rsplit('/').next()?;
    match rest.len() {
        0 => Some(name.to_owned()),
        1 => Some(format!("{name} and 1 other {noun}")),
        n => Some(format!("{name} and {n} other {noun}s")),
    }
}

// Only count explicit file destinations paired with literal download URLs.
fn downloads(mut args: &[&str]) -> Option<Outcome> {
    let mut paths = Vec::new();
    let mut urls = 0;
    while let Some((arg, rest)) = args.split_first() {
        args = rest;
        match *arg {
            "-o" | "--output" => {
                let (path, rest) = args.split_first()?;
                if !identifier(path) || path.starts_with('-') || *path == "/dev/null" {
                    return None;
                }
                paths.push(*path);
                args = rest;
            }
            "-w" | "--write-out" => args = args.get(1..)?,
            s if s.starts_with('-')
                && s.len() > 1
                && s[1..].chars().all(|c| "fsSL".contains(c)) => {}
            s if (s.starts_with("https://") || s.starts_with("http://"))
                && !s.contains(['{', '[']) =>
            {
                urls += 1
            }
            _ => return None,
        }
    }
    if urls != paths.len() {
        return None;
    }
    Some(read("downloaded").name(&targets(&paths, "file")?))
}

fn date(args: &[&str]) -> Option<Outcome> {
    let (zone, args) = match args {
        ["-u" | "--utc", rest @ ..] => ("UTC", rest),
        _ => ("local", args),
    };
    let target = match args {
        ["+%T" | "+%H:%M:%S" | "+%H:%M" | "+%R" | "+%H:%M:%S %Z"] => "time",
        ["+%F" | "+%Y-%m-%d"] => "date",
        [] | ["+%F %T" | "+%Y-%m-%d %H:%M:%S" | "+%Y-%m-%d %H:%M:%S %Z"] => "date and time",
        _ => return None,
    };
    Some(read("checked").name(&format!("{zone} {target}")))
}

fn nested(args: &[&str], depth: u8) -> Option<Outcome> {
    if let [script] = args {
        let argv = words(script)?;
        describe(
            &argv.iter().map(String::as_str).collect::<Vec<_>>(),
            depth + 1,
        )
    } else {
        describe(args, depth + 1)
    }
}

fn describe(argv: &[&str], depth: u8) -> Option<Outcome> {
    if depth > 4
        || argv.iter().any(|s| {
            matches!(
                *s,
                "--help" | "--version" | "--dry-run" | "--web" | "--preview"
            ) || s.starts_with("--dry-run=")
        })
    {
        return None;
    }
    let (program, args) = argv.split_first()?;
    let program = program.rsplit('/').next()?;
    let op = args.first().copied().unwrap_or_default();
    let files = || operands(args, &["-n", "-c", "--lines", "--bytes"]);
    let file = |verb| {
        let paths = files();
        match paths.as_slice() {
            [one] if !one.contains("://") => Some(read(verb).name(one.rsplit('/').next()?)),
            [_, _, ..] => Some(read(verb).name(&format!("{} files", paths.len()))),
            _ => None,
        }
    };
    Some(match program {
        "git" => return git::label(git_args(args)?),
        "date" => return date(args),
        "gh" => return github::label(args),
        "env" => {
            let at = args.iter().position(|s| !s.contains('='))?;
            return nested(&args[at..], depth);
        }
        "bash" | "sh" | "zsh" if matches!(op, "-c" | "-lc") => {
            return nested(args.get(1..2)?, depth);
        }
        "ssh" if identifier(op) && !op.starts_with('-') => nested(&args[1..], depth)
            .unwrap_or_else(|| read("ran remote command"))
            .text(" on ")
            .name(op),
        "rex" => match args {
            ["capture", ..] => read("read terminal output"),
            ["run", rest @ ..] => rest
                .iter()
                .position(|s| *s == "--")
                .and_then(|i| nested(&rest[i + 1..], depth))
                .map(|o| o.text(" in terminal"))
                .unwrap_or_else(|| read("ran command in terminal")),
            ["send" | "send-key", ..] => change("sent terminal input"),
            ["block", "close", ..] => change("closed terminal pane"),
            ["split", ..] | ["block", "new", ..] => change("created terminal pane"),
            ["session", "inspect", ..] => read("inspected terminal session"),
            ["window", "ls", ..] => read("listed terminal windows"),
            ["block", "ls", ..] => read("listed terminal panes"),
            _ => return None,
        },
        "cat" => return file("read"),
        "head" => return file("read first lines of"),
        "tail" => return file("read last lines of"),
        "wc" => return file("counted text in"),
        "find" => read("searched files"),
        "cp" | "mv" | "ln"
            if args.len() == 2
                && args
                    .iter()
                    .all(|p| !p.starts_with('-') && !p.contains("://")) =>
        {
            change(match program {
                "cp" => "copied",
                "mv" => "moved",
                _ => "linked",
            })
            .name(args[0])
            .text(" to ")
            .name(args[1])
        }
        "rm" | "mkdir" | "rmdir"
            if !args.is_empty()
                && args
                    .iter()
                    .all(|p| !p.starts_with('-') || matches!(*p, "-p" | "-r" | "-rf" | "--")) =>
        {
            let path = files();
            let [path] = path.as_slice() else { return None };
            if path.contains("://") {
                return None;
            }
            change(match program {
                "mkdir" => "created directory",
                "rmdir" => "removed directory",
                _ => "removed",
            })
            .name(path)
        }
        "mktemp" if !args.contains(&"-u") => change(if args.contains(&"-d") {
            "created temporary directory"
        } else {
            "created temporary file"
        }),
        "jq" => read("filtered JSON"),
        "curl" => downloads(args).unwrap_or_else(|| read("ran curl")),
        "cmp"
            if args.len() == 2
                && args
                    .iter()
                    .all(|arg| identifier(arg) && !arg.starts_with('-')) =>
        {
            read("compared").name(args[0]).text(" with ").name(args[1])
        }
        "pgrep" => read("searched processes"),
        "ps" => read("listed processes"),
        "df" if matches!(args,[path] | ["-h",path] if identifier(path) && path.starts_with('/')) => {
            read("checked disk space").shortened(
                read("checked")
                    .name(args.last()?.rsplit('/').next()?)
                    .text(" space"),
            )
        }
        "df" => read("checked disk space"),
        "which"
            if !args.is_empty() && args.iter().all(|s| identifier(s) && !s.starts_with('-')) =>
        {
            read("looked up executable").shortened(
                read(if args.len() == 1 {
                    "located"
                } else {
                    "checked"
                })
                .name(&args.join(", ")),
            )
        }
        "which" => read("looked up executable"),
        "ffprobe"
            if args
                .last()
                .is_some_and(|s| identifier(s) && !s.starts_with('-')) =>
        {
            read("inspected media")
                .shortened(read("inspected").name(args.last()?.rsplit('/').next()?))
        }
        "ffprobe" => read("inspected media"),
        "ffmpeg"
            if option(args, &["-frames:v"]) == Some("1")
                && let Some(input) = option(args, &["-i"]).filter(|s| identifier(s))
                && let Some(at) = option(args, &["-ss"]).filter(|s| s.parse::<f64>().is_ok()) =>
        {
            read("processed media").shortened(
                read("extracted")
                    .name(input.rsplit('/').next()?)
                    .text(" frame at ")
                    .name(at)
                    .text("s"),
            )
        }
        "ffmpeg" => read("processed media"),
        "cargo" | "go" | "npm" | "pnpm" | "yarn" | "bun" | "docker" | "tofu" | "terraform"
            if matches!(
                op,
                "test"
                    | "check"
                    | "clippy"
                    | "build"
                    | "fmt"
                    | "vet"
                    | "lint"
                    | "validate"
                    | "ps"
                    | "logs"
                    | "inspect"
                    | "run"
                    | "install"
                    | "mod"
                    | "list"
                    | "version"
            ) =>
        {
            read("ran").name(&format!("{program} {op}"))
        }
        "rustfmt"
            if args.iter().filter(|s| s.ends_with(".rs")).count() == 1
                && args
                    .last()
                    .is_some_and(|s| s.ends_with(".rs") && identifier(s)) =>
        {
            read("ran").name("rustfmt").shortened(
                read(if args.contains(&"--check") {
                    "checked formatting of"
                } else {
                    "formatted"
                })
                .name(args.last()?.rsplit('/').next()?),
            )
        }
        "rustfmt" | "gofmt" | "tflint" | "actionlint" | "ruff" | "eslint" => {
            read("ran").name(program)
        }
        _ => return None,
    })
}
