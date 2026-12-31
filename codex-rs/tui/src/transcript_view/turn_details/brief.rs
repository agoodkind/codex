//! [ag] Keep completed actions separate from their execution states and terminal width.
use super::Arc;
use super::ExecCell;
use super::HistoryCell;
use super::ToolGroup;
use super::TurnRow;
use super::command_results::Kind;
use super::command_results::Outcome;
use super::command_results::Part;
use crate::exec_cell::ExecCall;
use crate::history_cell::DynamicToolCallCell;
use crate::history_cell::McpToolCallCell;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_app_server_protocol::DynamicToolCallStatus;
use codex_protocol::parse_command::ParsedCommand;
use std::collections::HashMap;

mod layout; // [ag] Fit whole actions and counters to a single row.
#[cfg(test)]
mod replay; // [ag] Exercise the real transcript layout against saved commands.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum State {
    Pending,
    Done,
    Failed,
    Rejected,
    Interrupted,
}

impl State {
    fn shell(call: &ExecCall, results: &[Outcome]) -> Self {
        if call.duration.is_none() {
            return Self::Pending;
        }
        match call.output.as_ref().and_then(|o| o.exit_code) {
            None => Self::Rejected,
            Some(130) => Self::Interrupted,
            Some(0) => Self::Done,
            Some(_) if matches!(results, [op] if op.kind == Kind::Observation) => Self::Done,
            Some(_) => Self::Failed,
        }
    }

    fn tool(cell: &dyn HistoryCell) -> Self {
        if let Some(mcp) = cell.as_any().downcast_ref::<McpToolCallCell>() {
            return match mcp.success() {
                None => Self::Pending,
                Some(true) => Self::Done,
                Some(false) if mcp.interrupted() => Self::Interrupted,
                Some(false) => Self::Failed,
            };
        }
        if let Some(tool) = cell.as_any().downcast_ref::<DynamicToolCallCell>() {
            return match tool.completion() {
                (_, true) => Self::Interrupted,
                (DynamicToolCallStatus::InProgress, _) => Self::Pending,
                (DynamicToolCallStatus::Completed, _) => Self::Done,
                (DynamicToolCallStatus::Failed, _) => Self::Failed,
            };
        }
        if cell.is_pending_tool() {
            Self::Pending
        } else {
            Self::Done
        }
    }

    pub(super) fn mark(self) -> &'static str {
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
pub(in crate::transcript_view) struct Brief {
    actions: Vec<Action>,
    checkouts: Vec<super::related::Checkout>,
    first: Vec<State>,
    failed: usize,
    executed: usize,
    tools: usize,
    rejected: usize,
    interrupted: usize,
}

enum Action {
    Run(String),
    Read(String),
    Call(String),
    // Preserve link spans and distinct targets for repository operations.
    Result(Vec<Outcome>),
    Label(String),
    Joined,
}

impl Brief {
    fn record(&mut self, state: State, tool: bool, action: impl FnOnce() -> Action) {
        match state {
            State::Pending => return,
            State::Rejected => {
                self.rejected += 1;
                self.actions.push(Action::Label("1 rejected".into()));
            }
            State::Interrupted => {
                self.interrupted += 1;
                self.actions.push(Action::Label("1 interrupted".into()));
            }
            State::Done | State::Failed => {
                self.executed += 1;
                self.tools += usize::from(tool);
                self.failed += usize::from(state == State::Failed);
                self.actions.push(action());
            }
        }
    }

    pub(super) fn expanded(&self) -> Option<HyperlinkLine> {
        if self.failed + self.rejected + self.interrupted == 0 {
            return None;
        }
        Some(
            format!(
                "▾ {}{}",
                self.total(),
                if self.failed == 0 {
                    String::new()
                } else {
                    format!(", {} failed", self.failed)
                }
            )
            .into(),
        )
    }
}

impl TurnRow {
    pub(super) fn marks(&self) -> &[State] {
        match self {
            Self::Member { marks, .. } => marks,
            Self::Tools(group) => group.brief.as_ref().map_or(&[], |b| b.first.as_slice()),
            _ => &[],
        }
    }
}

// Outcome slots follow the reverse traversal of the original calls. Reconciliation
// leaves an empty slot for each action represented by another command.
pub(super) fn collect(
    group: &mut ToolGroup,
    cells: &[Arc<dyn HistoryCell>],
    active: Option<&dyn HistoryCell>,
) -> HashMap<usize, Vec<State>> {
    let mut marks = HashMap::new();
    if group
        .summary
        .outcomes
        .iter()
        .flatten()
        .any(|op| op.kind == Kind::NewReview)
        && !group
            .summary
            .outcomes
            .iter()
            .flatten()
            .any(|op| op.kind == Kind::Failure)
    {
        // Review creation owns an isolated row, even when the turn folds.
        return marks;
    }
    let mut brief = Brief::default();
    let mut slots = std::mem::take(&mut group.slots).into_iter().rev();
    let mut positions = vec![0; group.summary.outcomes.len()];
    let mut supported = false;
    for &(index, _) in group.members.iter().rev() {
        let Some(cell) = cells.get(index).map(AsRef::as_ref).or(active) else {
            continue;
        };
        let mut states = Vec::new();
        if let Some(exec) = cell.as_any().downcast_ref::<ExecCell>() {
            supported = true;
            for call in exec.iter_calls().filter(|c| !c.is_user_shell_command()) {
                let results = slots.next().flatten().map(|slot| {
                    positions[slot] = brief.actions.len();
                    &group.summary.outcomes[slot]
                });
                // An active exploration can include many finished reads followed by one pending call.
                let live;
                let results = if index == cells.len() && call.duration.is_some() {
                    live = super::command_results::Turn::default().detect(call);
                    (!live.is_empty()).then_some(&live)
                } else {
                    results
                };
                let state = State::shell(call, results.map_or(&[], Vec::as_slice));
                states.push(state);
                brief.record(state, false, || {
                    if matches!(results, Some(ops) if ops.is_empty()) {
                        return Action::Joined;
                    }
                    shell_action(call, state, results.map_or(&[], Vec::as_slice))
                });
            }
        } else {
            let state = State::tool(cell);
            supported |=
                cell.as_any().is::<McpToolCallCell>() || cell.as_any().is::<DynamicToolCallCell>();
            for name in cell.tool_summary_names() {
                states.push(state);
                brief.record(state, true, || Action::Call(clean(&name)));
            }
        }
        marks.insert(index, states);
    }
    if !supported || brief.executed + brief.rejected + brief.interrupted == 0 {
        return HashMap::new();
    }
    if brief.failed + brief.rejected + brief.interrupted == 0 {
        marks.clear();
    } else if let Some(anchor) = group.anchor {
        brief.first = marks.remove(&anchor).unwrap_or_default();
    }
    for mut checkout in std::mem::take(&mut group.worktrees) {
        checkout.switch = positions[checkout.switch];
        checkout.tree = positions[checkout.tree];
        checkout.branch = checkout.branch.map(|slot| positions[slot]);
        brief.checkouts.push(checkout);
    }
    group.brief = Some(Arc::new(brief));
    marks
}

fn clean(s: &str) -> String {
    s.lines()
        .next()
        .unwrap_or_default()
        .replace(char::is_control, " ")
}

fn shell_action(call: &ExecCall, state: State, results: &[Outcome]) -> Action {
    let raw = || {
        clean(&crate::exec_command::strip_bash_lc_and_escape(
            &call.command,
        ))
    };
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
        return match call.parsed.as_slice() {
            [ParsedCommand::Read { .. }] => Action::Read(String::new()),
            _ => Action::Run(String::new()),
        };
    }
    if let [op] = results {
        let op = op.compact.as_deref().unwrap_or(op);
        if op.kind == Kind::Inspection && op.verb == "ran" {
            return Action::Run(super::command_results::label(op));
        }
        if op.verb == "read"
            && let [Part::Name(name)] = op.parts.as_slice()
        {
            return Action::Read(clean(name));
        }
        if let Some(dir) = call
            .output
            .as_ref()
            .and_then(|o| o.activity.cwd.as_ref())
            .and_then(|p| p.file_name())
            .and_then(|f| f.to_str())
        {
            let dir = clean(dir);
            match (op.verb, op.parts.as_slice()) {
                ("checked working tree status", []) => {
                    return Action::Label(format!("Checked {dir} status"));
                }
                ("listed worktrees", []) => {
                    return Action::Label(format!("Listed {dir} worktrees"));
                }
                ("fetched", [Part::Name(remote)])
                    if !remote.contains('/') && !remote.contains(' ') =>
                {
                    return Action::Label(format!("Fetched {dir} from {remote}"));
                }
                _ => {}
            }
        }
    }
    if !results.is_empty() {
        return Action::Result(results.to_vec());
    }
    match call.parsed.as_slice() {
        [ParsedCommand::Read { name, path, .. }] => {
            let name = match name.as_str() {
                "SKILL.md" => {
                    if let Some(skill) = std::path::Path::new(path)
                        .parent()
                        .and_then(|p| p.file_name())
                    {
                        format!("{} skill", skill.to_string_lossy())
                    } else {
                        name.clone()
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
                _ => name.clone(),
            };
            Action::Read(clean(&name))
        }
        [
            ParsedCommand::Search {
                query: Some(query),
                path,
                ..
            },
        ] => {
            let target = path
                .as_deref()
                .map(|p| format!(" in {}", clean(p)))
                .unwrap_or_default();
            Action::Label(format!("Searched for {}{target}", clean(query)))
        }
        [
            ParsedCommand::ListFiles {
                path: Some(path), ..
            },
        ] => Action::Label(format!("Listed {}", clean(path))),
        _ => Action::Run(format!("Ran {}", raw())),
    }
}
