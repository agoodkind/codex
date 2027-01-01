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
use crate::history_cell::ViewImageHistoryCell;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_app_server_protocol::DynamicToolCallStatus;
use codex_command_results::brief as actions;
use codex_command_results::brief::Command;
pub(crate) use codex_command_results::brief::State;
use codex_command_results::brief::Summary;
use codex_command_results::brief::clean;
use codex_protocol::parse_command::ParsedCommand;
use std::collections::HashMap;

mod group; // [ag] Group matching actions in first-seen order.
mod layout; // [ag] Fit whole actions and counters to a single row.
pub(super) use layout::append;
mod priority; // [ag] Rank completed actions by result and target.
#[cfg(test)]
mod replay; // [ag] Exercise the real transcript layout against saved commands.
mod subject; // [ag] Translate command results into actions and targets.

fn tool_state(cell: &dyn HistoryCell) -> State {
    if let Some(mcp) = cell.as_any().downcast_ref::<McpToolCallCell>() {
        return match mcp.success() {
            None => State::Pending,
            Some(true) => State::Done,
            Some(false) if mcp.interrupted() => State::Interrupted,
            Some(false) => State::Failed,
        };
    }
    if let Some(tool) = cell.as_any().downcast_ref::<DynamicToolCallCell>() {
        return match tool.completion() {
            (_, true) => State::Interrupted,
            (DynamicToolCallStatus::InProgress, _) => State::Pending,
            (DynamicToolCallStatus::Completed, _) => State::Done,
            (DynamicToolCallStatus::Failed, _) => State::Failed,
        };
    }
    if cell.is_pending_tool() {
        State::Pending
    } else {
        State::Done
    }
}

type Action = actions::Action<HyperlinkLine>;

struct Entry {
    action: Action,
    phrase: Option<group::Phrase>,
    calls: usize,
    priority: priority::Priority,
}

#[derive(Clone)]
pub(crate) struct Mark {
    pub state: State,
    pub links: Vec<(String, String)>,
}

#[derive(Default)]
pub(in crate::transcript_view) struct Brief {
    actions: Vec<Entry>,
    summary: Summary,
    checkouts: Vec<super::related::Checkout>,
    first: Vec<Mark>,
    finished: bool,
}

impl std::ops::Deref for Brief {
    type Target = Summary;

    fn deref(&self) -> &Self::Target {
        &self.summary
    }
}

impl Brief {
    fn record(&mut self, state: State, call: Option<&ExecCall>, action: impl FnOnce() -> Action) {
        let Some(action) = self.summary.record(state, call.is_none(), action) else {
            return;
        };
        let phrase = if state == State::Done {
            subject::describe(&action, call)
        } else {
            None
        };
        let priority = priority::rank(&action);
        self.actions.push(Entry {
            action,
            phrase,
            calls: usize::from(!matches!(state, State::Rejected | State::Interrupted)),
            priority,
        });
    }
}

impl TurnRow {
    pub(super) fn marks(&self) -> &[Mark] {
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
    finished: bool,
) -> HashMap<usize, Vec<Mark>> {
    let mut marks = HashMap::new();
    if actions::standalone_review(&group.summary.outcomes) {
        return marks;
    }
    let mut brief = Brief::default();
    let mut complete = finished;
    let mut targets = Vec::new();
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
                let state = State::shell(
                    call.duration.is_some(),
                    call.output.as_ref().and_then(|output| output.exit_code),
                    results.map_or(&[], Vec::as_slice),
                );
                complete &= state != State::Pending;
                let ops = results.map_or(&[][..], Vec::as_slice);
                let links = ops
                    .iter()
                    .flat_map(|op| &op.parts)
                    .filter_map(priority::review_link)
                    .collect();
                states.push(Mark { state, links });
                if complete {
                    targets.push(priority::target(call, ops, state));
                }
                brief.record(state, Some(call), || {
                    if matches!(results, Some(ops) if ops.is_empty()) {
                        return Action::Joined;
                    }
                    shell_action(call, state, results.map_or(&[], Vec::as_slice))
                });
            }
        } else {
            let state = tool_state(cell);
            let image = cell.as_any().downcast_ref::<ViewImageHistoryCell>();
            supported |= image.is_some();
            supported |=
                cell.as_any().is::<McpToolCallCell>() || cell.as_any().is::<DynamicToolCallCell>();
            for name in cell.tool_summary_names() {
                complete &= state != State::Pending;
                states.push(Mark {
                    state,
                    links: Vec::new(),
                });
                if complete {
                    targets.push(None);
                }
                brief.record(state, None, || match image {
                    Some(image) => Action::Rich(image.brief_label()),
                    None => Action::Call(clean(&name)),
                });
            }
        }
        marks.insert(index, states);
    }
    if !supported || brief.is_empty() {
        return HashMap::new();
    }
    if let Some(anchor) = group.anchor {
        brief.first = marks.remove(&anchor).unwrap_or_default();
    }
    let associations = std::mem::take(&mut group.associations);
    for slot in associations.joined {
        if let Some(entry) = brief.actions.get_mut(positions[slot]) {
            entry.calls += 1;
        }
    }
    for mut checkout in associations.checkouts {
        checkout.switch = positions[checkout.switch];
        checkout.tree = positions[checkout.tree];
        checkout.branch = checkout.branch.map(|slot| positions[slot]);
        brief.checkouts.push(checkout);
    }
    if complete {
        brief.finish(targets);
    }
    group.brief = Some(Arc::new(brief));
    marks
}

fn shell_action(call: &ExecCall, state: State, results: &[Outcome]) -> Action {
    let command = match call.parsed.as_slice() {
        [ParsedCommand::Read { name, path, .. }] => Command::Read { name, path },
        [
            ParsedCommand::Search {
                query: Some(query),
                path,
                ..
            },
        ] => Command::Search {
            query,
            path: path.as_deref(),
        },
        [
            ParsedCommand::ListFiles {
                path: Some(path), ..
            },
        ] => Command::List(path),
        _ => Command::Run,
    };
    let directory = call
        .output
        .as_ref()
        .and_then(|output| output.activity.cwd.as_ref())
        .and_then(|path| path.file_name())
        .and_then(|file| file.to_str());
    let action = actions::shell_action(
        command,
        state,
        results,
        directory,
        || crate::exec_command::strip_bash_lc_and_escape(&call.command),
        super::command_results::label,
    );
    if state == State::Failed
        && matches!(&action,Action::Read(name)|Action::Run(name) if name.is_empty())
        && let Some(title) = call.output.as_ref().and_then(|o| o.activity.label.get())
    {
        return Action::Label(clean(title));
    }
    action
}
