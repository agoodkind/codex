//! Summarize successful Git and GitHub CLI commands in the transcript.

use codex_shell_command::bash;
use regex_lite::Regex;
use std::sync::LazyLock;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Outcome {
    pub(super) category: u8,
    pub(super) verb: &'static str,
    pub(super) target: String,
    pub(super) url: Option<String>,
}

pub(super) fn detect(call: &crate::exec_cell::ExecCall) -> Vec<Outcome> {
    let Some(output) = &call.output else {
        return Vec::new();
    };
    if call.duration.is_none() || output.exit_code != Some(0) {
        return Vec::new();
    }
    let text = output.aggregated_output();
    let script = match call.command.as_slice() {
        [script] => script.as_str(),
        argv => match bash::extract_bash_command(argv) {
            Some((_, script)) => script,
            None => return detect_commands([argv], text),
        },
    };
    if !script.contains("git") && !script.contains("gh") {
        return Vec::new();
    }
    let Some(tree) = bash::try_parse_shell(script) else {
        return Vec::new();
    };
    let Some(commands) = bash::try_parse_word_only_commands_sequence(&tree, script) else {
        return Vec::new();
    };
    // Only an && chain requires every command to succeed for the shell to exit zero.
    let node = tree.root_node();
    if node.named_child_count() != 1 {
        return Vec::new();
    }
    let Some(mut node) = node.named_child(0) else {
        return Vec::new();
    };
    while node.kind() == "list" {
        if node.child(1).is_none_or(|op| op.kind() != "&&")
            || node.child(2).is_none_or(|right| right.kind() != "command")
        {
            return Vec::new();
        }
        let Some(left) = node.child(0) else {
            return Vec::new();
        };
        node = left;
    }
    if node.kind() != "command" {
        return Vec::new();
    }
    detect_commands(commands.iter().map(Vec::as_slice), text)
}

fn detect_commands<'a>(
    commands: impl IntoIterator<Item = &'a [String]>,
    mut output: &str,
) -> Vec<Outcome> {
    let mut results = Vec::new();
    let mut commands = commands.into_iter().peekable();
    while let Some(argv) = commands.next() {
        let Some((program, args)) = argv.split_first() else {
            continue;
        };
        let args = args.iter().map(String::as_str).collect::<Vec<_>>();
        if args
            .iter()
            .any(|arg| matches!(*arg, "--help" | "-h" | "--dry-run"))
        {
            continue;
        }
        let Some(action) = (match program.rsplit('/').next() {
            Some("git") => git(&args),
            Some("gh") => github(&args),
            _ => None,
        }) else {
            continue;
        };
        // Each command can claim a line of the shared shell output only once.
        let mut remaining = output;
        let mut fallback = None;
        for line in output.split_inclusive('\n') {
            remaining = &remaining[line.len()..];
            let line = crate::exec_cell::command_output_line(line.trim_end_matches('\n'));
            let plain;
            let line = if line.contains('\x1b') {
                plain = crate::exec_cell::plain_output_text(line.into_owned());
                plain.trim()
            } else {
                line.trim()
            };
            let Some(result) = action.outcome(line) else {
                continue;
            };
            if matches!(action, Action::PullRequest(..))
                && commands.peek().is_none()
                && !line.contains("https://github.com/")
            {
                fallback.get_or_insert(result);
                continue;
            }
            fallback = None;
            output = remaining;
            if !results.contains(&result) {
                results.push(result);
            }
            if commands.peek().is_some()
                || !matches!(action, Action::Push | Action::Commit("cherry-picked"))
            {
                break;
            }
        }
        if let Some(result) = fallback
            && !results.contains(&result)
        {
            results.push(result);
        }
    }
    results
}

enum Action<'a> {
    Commit(&'static str),
    Push,
    Merge(&'a str),
    Rebase(&'a str),
    PullRequest(&'static str, Option<&'a str>),
}

impl Action<'_> {
    fn outcome(&self, line: &str) -> Option<Outcome> {
        let (category, verb, target) = match *self {
            Self::Commit(verb) => {
                let (header, _) = line.strip_prefix('[')?.split_once(']')?;
                let (_, hash) = header.rsplit_once(' ')?;
                if !(6..=64).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                (0, verb, &hash[..6])
            }
            Self::Push => {
                let captures = PUSH.captures(line)?;
                (1, "pushed to", captures.name("branch")?.as_str())
            }
            Self::Merge(branch) if line == "Fast-forward" || line.starts_with("Merge made by ") => {
                (2, "merged", branch)
            }
            Self::Rebase(branch) if line.starts_with("Successfully rebased") => {
                (2, "rebased onto", branch)
            }
            Self::PullRequest(verb, repo) => return pull_request(verb, repo, line),
            _ => return None,
        };
        Some(Outcome {
            category,
            verb,
            target: target.to_owned(),
            url: None,
        })
    }
}

static PUSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\*\s+\[new branch\]|\+?\s*[0-9a-fA-F]+\.{2,3}[0-9a-fA-F]+)\s+\S+ -> (?:refs/heads/)?(?P<branch>\S+)")
        .unwrap_or_else(|err| panic!("invalid push regex: {err}"))
});

fn git<'a>(mut args: &[&'a str]) -> Option<Action<'a>> {
    while let [flag, rest @ ..] = args {
        args = match *flag {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                rest.split_first()?.1
            }
            "--no-pager"
            | "-P"
            | "--paginate"
            | "-p"
            | "--bare"
            | "--no-optional-locks"
            | "--literal-pathspecs"
            | "--no-replace-objects" => rest,
            value
                if value.starts_with("-C")
                    || value.starts_with("-c")
                    || (value.starts_with("--") && value.contains('=')) =>
            {
                rest
            }
            _ => break,
        };
    }
    let (operation, args) = args.split_first()?;
    match *operation {
        "commit" if args.contains(&"--amend") => Some(Action::Commit("amended commit")),
        "commit" => Some(Action::Commit("committed")),
        "cherry-pick" => Some(Action::Commit("cherry-picked")),
        "push"
            if !args
                .iter()
                .any(|arg| matches!(*arg, "-n" | "-d" | "--delete")) =>
        {
            Some(Action::Push)
        }
        "merge" => branch(args).map(Action::Merge),
        "rebase" => branch(args).map(Action::Rebase),
        _ => None,
    }
}

fn branch<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut words = args.iter().copied();
    while let Some(word) = words.next() {
        match word {
            "--onto" => return words.next(),
            "-m" | "--message" | "-s" | "--strategy" | "-X" | "--strategy-option" | "-x"
            | "--exec" | "-F" | "--file" => {
                words.next()?;
            }
            value if value.starts_with("--onto=") => return value.strip_prefix("--onto="),
            value if value.starts_with('-') => {}
            value => return Some(value),
        }
    }
    None
}

fn github<'a>(mut args: &[&'a str]) -> Option<Action<'a>> {
    let mut repo = None;
    let mut command = Vec::new();
    while let [arg, rest @ ..] = args {
        args = rest;
        match *arg {
            "-R" | "--repo" | "-H" | "--head" | "--hostname" => {
                let (value, tail) = rest.split_first()?;
                if matches!(*arg, "-R" | "--repo") {
                    repo = Some(*value);
                }
                args = tail;
            }
            value if value.starts_with("--repo=") => repo = value.strip_prefix("--repo="),
            value if value.starts_with("-R") => repo = value.strip_prefix("-R"),
            value if value.starts_with("--hostname=") => {}
            _ => command.push(*arg),
        }
    }
    let ["pr", action, args @ ..] = command.as_slice() else {
        return None;
    };
    let verb = match *action {
        "create" if !args.contains(&"--web") && !args.contains(&"-w") => "created",
        "edit" => "edited",
        "merge" if !args.contains(&"--auto") && !args.contains(&"--disable-auto") => "merged",
        "comment" if !args.contains(&"--delete-last") => "commented on",
        "close" => "closed",
        "ready" if !args.contains(&"--undo") => "marked ready",
        _ => return None,
    };
    Some(Action::PullRequest(verb, repo))
}

static PR_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s(<])(?P<url>https://github\.com/[\w.-]+/(?P<repo>[\w.-]+)/pull/(?P<number>[0-9]+))(?:$|[\s/?#)>.,])")
        .unwrap_or_else(|err| panic!("invalid pull request URL regex: {err}"))
});

static PR_NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:^|\s)(?:(?P<repo>[\w.-]+/[\w.-]+)#|(?:pull request|PR)\s+#?)(?P<number>[0-9]+)\b",
    )
    .unwrap_or_else(|err| panic!("invalid pull request number regex: {err}"))
});

fn pull_request(verb: &'static str, repo: Option<&str>, line: &str) -> Option<Outcome> {
    if let Some(found) = PR_URL.captures(line) {
        return Some(Outcome {
            category: 3,
            verb,
            target: format!("{}#{}", &found["repo"], &found["number"]),
            url: Some(found["url"].to_owned()),
        });
    }
    let found = PR_NUMBER.captures(line)?;
    let number = &found["number"];
    let repo = found.name("repo").map(|value| value.as_str()).or(repo);
    let (target, url) = match repo.and_then(|value| value.split_once('/')) {
        Some((owner, name))
            if [owner, name].iter().all(|part| {
                !part.is_empty()
                    && !matches!(*part, "." | "..")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            }) =>
        {
            (
                format!("{name}#{number}"),
                Some(format!("https://github.com/{owner}/{name}/pull/{number}")),
            )
        }
        _ => (format!("PR #{number}"), None),
    };
    Some(Outcome {
        category: 3,
        verb,
        target,
        url,
    })
}
