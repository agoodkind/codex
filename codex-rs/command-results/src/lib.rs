//! Summarize completed commands from the arguments and output saved in the transcript.

use codex_shell_command::bash;
use regex_lite::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;

pub use lookups::Branch;
pub use lookups::Review;
pub use make::running_make;

type PlainLine = fn(&str) -> Cow<'_, str>;

fn pattern(expression: &str) -> Regex {
    Regex::new(expression).unwrap_or_else(|err| panic!("invalid command result pattern: {err}"))
}

mod activity; // [ag] Interpret literal commands for transcript labels.
pub use activity::activity;
pub use activity::attempt;
pub use activity::listing;
pub use activity::local_review;
pub mod brief;
mod builds;
mod github;
pub mod group;
mod infrastructure;
mod lookups; // [ag] Match pull request lookups to confirmed push destinations.
mod make; // [ag] Describe active and completed Make invocations.
mod reviews;
mod tools;

/// A receipt without a queue flag confirms immediate delivery.
pub fn thread_receipt(id: &str, receipt: &serde_json::Value) -> Option<bool> {
    if receipt.get("threadId")?.as_str()? != id {
        return None;
    }
    match receipt.get("queued") {
        Some(value) => value.as_bool(),
        None => Some(false),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Commit,
    Push,
    Branch,
    Review,
    Lookup,
    Inspection,
    Attempt,
    /// The command reported an ordinary result through a nonzero exit code.
    Observation,
    NewReview,
    Check,
    Build,
    Resource,
    Failure,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Text(&'static str),
    Name(String),
    Link(String, String),
    Directory(String, String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub kind: Kind,
    pub verb: &'static str,
    pub parts: Vec<Part>,
    pub compact: Option<Box<Outcome>>,
    pub push: Option<Branch>,
}

impl Outcome {
    fn new(kind: Kind, verb: &'static str) -> Self {
        Self {
            kind,
            verb,
            parts: Vec::new(),
            compact: None,
            push: None,
        }
    }

    fn shortened(mut self, heading: Outcome) -> Self {
        self.compact = Some(Box::new(heading));
        self
    }

    fn short_review(verb: &'static str, target: Part) -> Self {
        let heading = Self::new(Kind::Review, verb);
        if matches!(target, Part::Link(..)) {
            heading.part(target)
        } else {
            heading.pr(target)
        }
    }

    fn part(mut self, part: Part) -> Self {
        self.parts.push(part);
        self
    }

    fn directory(self, path: &str) -> Self {
        self.part(Part::Directory(path.to_owned(), path.to_owned()))
    }

    fn name(mut self, value: &str) -> Self {
        self.parts.push(Part::Name(value.to_owned()));
        self
    }

    fn text(mut self, value: &'static str) -> Self {
        self.parts.push(Part::Text(value));
        self
    }

    fn with(self, preposition: &'static str, value: Option<&str>) -> Self {
        match value {
            Some(value) => self.text(preposition).name(value),
            None => self,
        }
    }
}

// Turn indexing visits later confirmations before the corresponding merge.
#[derive(Default)]
pub struct Turn {
    heads: lookups::Heads,
    merged: std::collections::HashMap<String, (String, String)>,
}

impl Turn {
    pub fn finish_indexing(&mut self) {
        self.merged.clear();
    }

    /// Keep the parser implementation out of the terminal UI's compilation units.
    #[inline(never)]
    pub fn detect(
        &mut self,
        command: &[String],
        text: &str,
        branch: Option<&str>,
        exit: i32,
        plain_line: PlainLine,
    ) -> Vec<Outcome> {
        let script = match command {
            [script] => script.as_str(),
            argv => match bash::extract_bash_command(argv) {
                Some((_, script)) => script,
                None => return self.detect_commands(&[argv], text, branch, exit, plain_line),
            },
        };
        if !tools::might_match(script) {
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
        self.detect_commands(
            &commands.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            text,
            branch,
            exit,
            plain_line,
        )
    }

    fn detect_commands(
        &mut self,
        commands: &[&[String]],
        mut output: &str,
        branch: Option<&str>,
        exit: i32,
        plain_line: PlainLine,
    ) -> Vec<Outcome> {
        // A shell chain shares one output stream and one exit code. Only parse
        // whole reports when a single command owns the output.
        if let [argv] = commands
            && let Some((program, args)) = argv.split_first()
        {
            let args = args.iter().map(String::as_str).collect::<Vec<_>>();
            if let Some(results) = tools::detect(program, &args, output, exit, plain_line) {
                return results;
            }
        }
        if exit != 0 {
            return Vec::new();
        }
        let mut results = Vec::new();
        let single = commands.len() == 1;
        let mut commands = commands.iter().peekable();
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
                Some("gh") => github::parse(&args).map(Action::PullRequest),
                _ => None,
            }) else {
                continue;
            };
            if let Action::PullRequest(pr) = &action {
                if pr.record_view(output, self) {
                    if single && let Some(result) = pr.viewed(output, &mut self.heads) {
                        results.push(result);
                    }
                    continue;
                }
                if let Some(confirmed) = pr.confirmed_merge(self) {
                    results.push(confirmed);
                    continue;
                }
            }
            let destination = if single && matches!(action, Action::Push(_)) {
                self.heads.destination(output)
            } else {
                None
            };
            // Each command can claim a line of the shared shell output only once.
            let mut remaining = output;
            let mut fallback = None;
            for line in output.split_inclusive(['\r', '\n']) {
                remaining = &remaining[line.len()..];
                let line = plain_line(line.trim_end_matches('\n'));
                let Some(result) = action.outcome(line.trim(), branch, self, destination) else {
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
                    || !matches!(action, Action::Push(_) | Action::Commit("cherry-picked", _))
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
}

enum Action<'a> {
    Commit(&'static str, Option<&'a str>),
    Push(Option<&'a str>),
    Merge(Vec<&'a str>),
    Rebase(&'a str, Option<&'a str>),
    PullRequest(github::PullRequest<'a>),
}

impl Action<'_> {
    fn outcome(
        &self,
        line: &str,
        branch: Option<&str>,
        turn: &Turn,
        repository: Option<&str>,
    ) -> Option<Outcome> {
        let outcome = match self {
            Self::Commit(verb, source) => {
                let (header, _) = line.strip_prefix('[')?.split_once(']')?;
                let (head, hash) = header.rsplit_once(' ')?;
                if !(6..=64).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let head = head.strip_suffix(" (root-commit)").unwrap_or(head);
                let preposition = match *verb {
                    "committed" => " to ",
                    "amended commit" => " on ",
                    _ => " onto ",
                };
                let id = source.unwrap_or(hash);
                let id = if id.len() >= 6 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
                    &id[..6]
                } else {
                    id
                };
                Outcome::new(Kind::Commit, verb)
                    .name(id)
                    .text(preposition)
                    .name(head)
            }
            Self::Push(remote) => {
                let captures = PUSH.captures(line)?;
                let source = &captures["source"];
                let source = if source == "HEAD" {
                    branch.unwrap_or(source)
                } else {
                    source
                };
                let destination = &captures["branch"];
                let target = match remote {
                    Some(remote) => format!("{remote}/{destination}"),
                    None => destination.to_owned(),
                };
                let mut result = Outcome::new(Kind::Push, "pushed")
                    .name(source)
                    .text(" to ")
                    .name(&target);
                if let Some(repo) = repository {
                    result.push = Some(turn.heads.branch(repo, destination));
                }
                result
            }
            Self::Merge(sources)
                if line == "Fast-forward" || line.starts_with("Merge made by ") =>
            {
                let mut result = Outcome::new(Kind::Branch, "merged");
                for (index, source) in sources.iter().enumerate() {
                    if index > 0 {
                        result = result.text(if index + 1 == sources.len() {
                            " and "
                        } else {
                            ", "
                        });
                    }
                    result = result.name(source);
                }
                result.with(" into ", branch)
            }
            Self::Rebase(onto, from) => {
                let head = line
                    .strip_prefix("Successfully rebased and updated ")?
                    .strip_suffix('.')?;
                let head = head.strip_prefix("refs/heads/").unwrap_or(head);
                Outcome::new(Kind::Branch, "rebased")
                    .name(head)
                    .with(" from ", *from)
                    .text(" onto ")
                    .name(onto)
            }
            Self::PullRequest(pr) => return pr.outcome(line, branch, turn),
            _ => return None,
        };
        Some(outcome)
    }
}

static PUSH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\*\s+\[new branch\]|\+?\s*[0-9a-fA-F]+\.{2,3}[0-9a-fA-F]+)\s+(?:refs/heads/)?(?P<source>\S+) -> (?:refs/heads/)?(?P<branch>\S+)")
        .unwrap_or_else(|err| panic!("invalid push regex: {err}"))
});

fn git_args<'a, 'b>(mut args: &'b [&'a str]) -> Option<&'b [&'a str]> {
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
    Some(args)
}

fn git<'a>(args: &[&'a str]) -> Option<Action<'a>> {
    let (operation, args) = git_args(args)?.split_first()?;
    match *operation {
        "commit" if args.contains(&"--amend") => Some(Action::Commit("amended commit", None)),
        "commit" => Some(Action::Commit("committed", None)),
        "cherry-pick" => {
            let (_, refs) = revisions(operation, args)?;
            let source = match refs.as_slice() {
                [source] if !source.contains("..") && !source.contains('^') => Some(*source),
                _ => None,
            };
            Some(Action::Commit("cherry-picked", source))
        }
        "push" => {
            let mut words = args.iter().copied();
            let mut remote = None;
            while let Some(word) = words.next() {
                match word {
                    "-n" | "-d" | "--delete" => return None,
                    "--repo" => remote = words.next(),
                    "--receive-pack" | "--exec" | "-o" | "--push-option" => {
                        words.next()?;
                    }
                    flag if flag.starts_with("--repo=") => remote = flag.strip_prefix("--repo="),
                    flag if flag.starts_with('-') => {}
                    value if remote.is_none() => remote = Some(value),
                    _ => {}
                }
            }
            // A URL can include credentials. Show only a remote name.
            Some(Action::Push(remote.filter(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            })))
        }
        "merge" => {
            let (_, refs) = revisions(operation, args)?;
            (!refs.is_empty()).then_some(Action::Merge(refs))
        }
        "rebase" => {
            let (onto, refs) = revisions(operation, args)?;
            let upstream = refs.first().copied();
            Some(Action::Rebase(onto.or(upstream)?, onto.and(upstream)))
        }
        _ => None,
    }
}

fn revisions<'a>(operation: &str, args: &[&'a str]) -> Option<(Option<&'a str>, Vec<&'a str>)> {
    let mut words = args.iter().copied();
    let mut refs = Vec::new();
    let mut onto = None;
    while let Some(word) = words.next() {
        match word {
            "--onto" => onto = Some(words.next()?),
            "-m" if operation == "rebase" => {}
            "-x" if operation == "rebase" => {
                words.next()?;
            }
            "-m" | "--message" | "-s" | "--strategy" | "-X" | "--strategy-option" | "--exec"
            | "-F" | "--file" | "--mainline" | "--into-name" | "--cleanup" | "--author-date"
            | "--empty" | "--whitespace" => {
                words.next()?;
            }
            "--" => {
                refs.extend(words);
                break;
            }
            value if value.starts_with("--onto=") => onto = value.strip_prefix("--onto="),
            value if value.starts_with('-') => {}
            value => refs.push(value),
        }
    }
    Some((onto, refs))
}
