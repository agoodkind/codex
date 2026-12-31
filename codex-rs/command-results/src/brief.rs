//! [ag] Classify transcript actions and count execution states before the terminal fits a row.

use super::Kind;
use super::Outcome;
use super::Part;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Pending,
    Done,
    Failed,
    Rejected,
    Interrupted,
}

impl State {
    pub fn shell(finished: bool, exit_code: Option<i32>, results: &[Outcome]) -> Self {
        if !finished {
            return Self::Pending;
        }
        match exit_code {
            None => Self::Rejected,
            Some(130) => Self::Interrupted,
            Some(0) => Self::Done,
            Some(_) if matches!(results, [op] if op.kind == Kind::Observation) => Self::Done,
            Some(_) => Self::Failed,
        }
    }

    pub fn mark(self) -> &'static str {
        match self {
            Self::Pending => "",
            Self::Done => "✓ ",
            Self::Failed => "✗ ",
            Self::Rejected => "Rejected: ",
            Self::Interrupted => "Interrupted: ",
        }
    }
}

#[derive(Default)]
pub struct Summary {
    pub failed: usize,
    pub executed: usize,
    pub tools: usize,
    pub rejected: usize,
    pub interrupted: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action<Rich> {
    Run(String),
    Program(String, String),
    Target(&'static str, String, String),
    Rich(Rich),
    Read(String),
    Call(String),
    // Preserve link spans and distinct targets for repository operations.
    Result(Vec<Outcome>),
    Label(String),
    Joined,
}

impl Summary {
    pub fn record<Rich>(
        &mut self,
        state: State,
        tool: bool,
        action: impl FnOnce() -> Action<Rich>,
    ) -> Option<Action<Rich>> {
        match state {
            State::Pending => None,
            State::Rejected => {
                self.rejected += 1;
                Some(Action::Label("1 rejected".into()))
            }
            State::Interrupted => {
                self.interrupted += 1;
                Some(Action::Label("1 interrupted".into()))
            }
            State::Done | State::Failed => {
                self.executed += 1;
                self.tools += usize::from(tool);
                self.failed += usize::from(state == State::Failed);
                Some(action())
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.executed + self.rejected + self.interrupted == 0
    }

    pub fn has_issues(&self) -> bool {
        self.failed + self.rejected + self.interrupted != 0
    }
}

/// A new review gets a separate link row unless a failed command also needs a summary.
pub fn standalone_review(outcomes: &[Vec<Outcome>]) -> bool {
    outcomes
        .iter()
        .flatten()
        .any(|op| op.kind == Kind::NewReview)
        && !outcomes.iter().flatten().any(|op| op.kind == Kind::Failure)
}

pub enum Command<'a> {
    Read {
        name: &'a str,
        path: &'a Path,
    },
    Search {
        query: &'a str,
        path: Option<&'a str>,
    },
    List(&'a str),
    Run,
}

pub fn clean(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .replace(char::is_control, " ")
}

pub fn shell_action<Rich>(
    command: Command<'_>,
    state: State,
    results: &[Outcome],
    directory: Option<&str>,
    raw: impl FnOnce() -> String,
    label: fn(&Outcome) -> String,
) -> Action<Rich> {
    if state == State::Failed {
        // Keep confirmed work and links even if a later step in this command failed.
        if let [confirmed @ .., failure] = results
            && failure.kind == Kind::Failure
            && !confirmed.is_empty()
            && confirmed
                .iter()
                .all(|op| matches!(op.kind, Kind::Check | Kind::Review | Kind::NewReview))
        {
            return Action::Result(confirmed.to_vec());
        }
        if let [op] = results
            && op.kind == Kind::Build
            && let [Part::Name(name), ..] = op.parts.as_slice()
            && name.starts_with("make")
        {
            let mut action = op.clone();
            action.verb = "ran";
            action.parts.truncate(1);
            if let Some(dir) = op.parts.iter().find(|p| matches!(p, Part::Directory(..))) {
                action.parts.extend([Part::Text(" in "), dir.clone()]);
            }
            return Action::Result(vec![action]);
        }
        return match command {
            Command::Read { .. } => Action::Read(String::new()),
            _ => Action::Run(String::new()),
        };
    }
    if let [op] = results {
        let op = op.compact.as_deref().unwrap_or(op);
        if op.kind == Kind::Inspection && op.verb == "ran" {
            if let [Part::Name(program)] = op.parts.as_slice()
                && let Some((tool, task)) = program.split_once(' ')
            {
                return Action::Program(tool.into(), task.into());
            }
            return Action::Run(label(op));
        }
        if op.verb == "read"
            && let [Part::Name(name)] = op.parts.as_slice()
        {
            return Action::Read(clean(name));
        }
        if let Some(dir) = directory {
            let dir = clean(dir);
            match (op.verb, op.parts.as_slice()) {
                ("checked working tree status", []) => {
                    return Action::Target("Checked", dir, " status".into());
                }
                ("listed worktrees", []) => {
                    return Action::Target("Listed", dir, " worktrees".into());
                }
                ("fetched", [Part::Name(remote)])
                    if !remote.contains('/') && !remote.contains(' ') =>
                {
                    return Action::Target("Fetched", dir, format!(" from {remote}"));
                }
                _ => {}
            }
        }
    }
    if !results.is_empty() {
        return Action::Result(results.to_vec());
    }
    match command {
        Command::Read { name, path } => {
            let name = match name {
                "SKILL.md" => {
                    if let Some(skill) = path.parent().and_then(|p| p.file_name()) {
                        format!("{} skill", skill.to_string_lossy())
                    } else {
                        name.to_owned()
                    }
                }
                "Cargo.toml" | "config.toml" => path
                    .to_string_lossy()
                    .rsplit('/')
                    .take(2)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("/"),
                _ => name.to_owned(),
            };
            Action::Read(clean(&name))
        }
        Command::Search { query, path } => {
            let target = path
                .map(|p| format!(" in {}", clean(p)))
                .unwrap_or_default();
            Action::Target("Searched for", clean(query), target)
        }
        Command::List(path) => Action::Target("Listed", clean(path), String::new()),
        Command::Run => Action::Run(format!("Ran {}", clean(&raw()))),
    }
}
