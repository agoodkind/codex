//! [ag] Keep command summaries short without changing the command rows.
use super::Arc;
use super::ExecCell;
use super::HistoryCell;
use super::ToolGroup;
use super::command_results::Kind;
use super::command_results::Outcome;
use super::command_results::Part;
use codex_protocol::parse_command::ParsedCommand;

struct Clause {
    verb: &'static str,
    label: String,
    count: usize,
}

impl Clause {
    fn text(&self) -> String {
        if self.count == 1 {
            return self.label.clone();
        }
        if self.verb == "lookup" {
            return format!("{} lookups", self.count);
        }
        let unit = match self.verb {
            "read" | "viewed" | "listed" | "inspected" | "resolved" | "checked" | "compared" => {
                "items"
            }
            "searched" => "times",
            "called" => "tools",
            _ => "commands",
        };
        format!("{} {} {unit}", self.verb, self.count)
    }
}

fn attempted(op: &Outcome) -> String {
    let mut label = op.verb.to_owned();
    label.push(' ');
    for part in &op.parts {
        match part {
            Part::Text(" (exit " | " (" | ", ") => break,
            Part::Text(t) => label.push_str(t),
            Part::Name(n) => label.push_str(n),
            _ => break,
        }
    }
    label.trim_end().to_owned()
}

// Count operations only after Git reconciliation has associated each branch
// with its worktree. Individual command rows retain the original targets.
pub(super) fn combine_changes(results: &mut [Vec<Outcome>]) {
    let mut seen = std::collections::HashMap::new();
    let mut shown = 0;
    for index in (0..results.len()).rev() {
        let [op] = results[index].as_slice() else {
            shown += results[index].len();
            continue;
        };
        let (verb, unit) = match (op.kind, op.verb) {
            (Kind::Attempt, v) if v.starts_with("tried to") => ("tried", "commands"),
            (Kind::Branch, "created worktree") => ("created", "worktrees"),
            (Kind::Branch, "removed worktree") => ("removed", "worktrees"),
            (Kind::Branch, "moved worktree") => ("moved", "worktrees"),
            (Kind::Branch, "created branch") => ("created", "branches"),
            (Kind::Branch, "deleted branch") => ("deleted", "branches"),
            (Kind::Branch, "renamed branch") => ("renamed", "branches"),
            (Kind::Resource, "created directory") => ("created", "directories"),
            (Kind::Resource, "removed directory") => ("removed", "directories"),
            (Kind::Resource, "created temporary directory") => ("created", "temporary directories"),
            (Kind::Resource, "created temporary file") => ("created", "temporary files"),
            (Kind::Resource, "created terminal pane") => ("created", "terminal panes"),
            (Kind::Resource, "closed terminal pane") => ("closed", "terminal panes"),
            (Kind::Resource, "copied" | "moved" | "linked" | "removed") => (op.verb, "paths"),
            _ => {
                shown += 1;
                continue;
            }
        };
        // Keep every hidden call in the remaining tool count.
        if shown >= 2 && !seen.contains_key(&(verb, unit)) {
            continue;
        }
        let (first, count) = seen.entry((verb, unit)).or_insert((index, 0usize));
        *count += 1;
        if *first == index {
            shown += 1;
        } else {
            results[index].clear();
        }
    }
    let mut counts = seen.into_iter().collect::<Vec<_>>();
    counts.sort_unstable_by_key(|(_, (index, _))| std::cmp::Reverse(*index));
    let mut last: Option<(usize, &str)> = None;
    for ((verb, unit), (first, count)) in counts {
        if count > 1 {
            if let Some((prior, previous)) = last
                && previous == verb
                && results[first + 1..prior].iter().all(Vec::is_empty)
            {
                results[prior][0].parts.extend([
                    Part::Text(" and "),
                    Part::Name(count.to_string()),
                    Part::Text(" "),
                    Part::Text(unit),
                ]);
                results[first].clear();
                last = None;
                continue;
            }
            let op = &mut results[first][0];
            op.verb = verb;
            op.parts = vec![
                Part::Name(count.to_string()),
                Part::Text(" "),
                Part::Text(unit),
            ];
            op.compact = None;
            last = Some((first, verb));
        }
    }
}

fn push(groups: &mut Vec<Clause>, verb: &'static str, label: String) {
    if !verb.is_empty()
        && let Some(existing) = groups.iter_mut().find(|g| g.verb == verb)
    {
        existing.count += 1;
    } else {
        groups.push(Clause {
            verb,
            label,
            count: 1,
        });
    }
}

pub(super) fn collect(group: &ToolGroup, cells: &[Arc<dyn HistoryCell>]) -> Option<String> {
    let outcomes = &group.summary.outcomes;
    if group.declined > 0 || (outcomes.is_empty() && group.call_count == 1) {
        return None;
    }
    if outcomes.len() == 2
        && group.ran == 2
        && outcomes
            .iter()
            .flatten()
            .all(|o| o.kind == Kind::Inspection && o.verb != "ran")
    {
        // Retain the existing two-target repository and revision summaries.
        return None;
    }
    let mut slots = outcomes.iter().rev();
    let mut groups: Vec<Clause> = Vec::new();
    let mut commands = 0;
    for &(index, _) in group.members.iter().rev() {
        let Some(cell) = cells.get(index) else {
            // The live tail has no result yet. Expansion still shows its input.
            continue;
        };
        let Some(exec) = cell.as_any().downcast_ref::<ExecCell>() else {
            if cell.is_pending_tool() {
                continue;
            }
            for mut label in cell.tool_call_labels() {
                if let Some(initial) = label.get_mut(..1) {
                    initial.make_ascii_lowercase();
                }
                push(&mut groups, "called", label);
            }
            continue;
        };
        let mut names = None;
        let mut labels = None;
        for (i, call) in exec
            .iter_calls()
            .filter(|c| !c.is_user_shell_command())
            .enumerate()
        {
            if call.duration.is_none() {
                if super::command_results::running_make(call).is_some() {
                    slots.next()?;
                }
                continue;
            }
            let output = call.output.as_ref()?;
            commands += 1;
            let label = output.activity.label.get();
            let result = if label.is_some() {
                Some(slots.next()?)
            } else {
                None
            };
            // Once a run has a count, a new command can only increment it.
            // Keep failures and specific diagnostics in their own positions.
            if output.exit_code == Some(0)
                && !result.is_some_and(|ops| {
                    ops.iter()
                        .any(|op| matches!(op.kind, Kind::Attempt | Kind::Failure))
                })
                && let Some(run) = groups.iter_mut().find(|g| g.verb == "ran" && g.count >= 2)
            {
                run.count += 1;
                continue;
            }
            let Some(label) = label else {
                if output.exit_code != Some(0) {
                    return None;
                }
                let verb = match call.parsed.as_slice() {
                    [ParsedCommand::Read { .. }] => "read",
                    [ParsedCommand::Search { .. }] => "searched",
                    [ParsedCommand::ListFiles { .. }] => "listed",
                    _ => "ran",
                };
                // Retain the standalone label until another command completes.
                if verb == "ran" && (group.ran + group.explored > 1 || !outcomes.is_empty()) {
                    let name = names
                        .get_or_insert_with(|| cell.tool_summary_names())
                        .get(i)?;
                    push(&mut groups, verb, format!("ran {name}"));
                } else {
                    let mut label = labels
                        .get_or_insert_with(|| cell.tool_call_labels())
                        .get(i)?
                        .clone();
                    if let Some(initial) = label.get_mut(..1) {
                        initial.make_ascii_lowercase()
                    }
                    push(&mut groups, verb, label);
                }
                continue;
            };
            let [op] = result?.as_slice() else {
                return None;
            };
            if op.kind == Kind::Attempt
                && let Some(short) = op.compact.as_deref()
            {
                match short.parts.as_slice() {
                    [Part::Text(command)] if short.verb.is_empty() => {
                        push(&mut groups, "lookup", command.to_string());
                    }
                    [] => push(
                        &mut groups,
                        short.verb.split_whitespace().next()?,
                        short.verb.to_owned(),
                    ),
                    _ => return None,
                }
                continue;
            }
            if op.push.is_some()
                || op.compact.is_some()
                || op
                    .parts
                    .iter()
                    .any(|p| matches!(p, Part::Link(..) | Part::Directory(..)))
            {
                return None;
            }
            if op.kind == Kind::Attempt && op.verb.starts_with("tried to") {
                push(&mut groups, "tried", attempted(op));
                continue;
            }
            if op.kind == Kind::Attempt {
                // A specific diagnostic is neither an attempt nor a successful run.
                let mut status = label.clone();
                if op.verb.starts_with(char::is_lowercase)
                    && let Some(start) = status.get_mut(..1)
                {
                    start.make_ascii_lowercase()
                }
                push(&mut groups, "", status);
                continue;
            }
            let verb = op.verb.split_whitespace().next()?;
            if op.kind != Kind::Inspection
                || !matches!(
                    verb,
                    "ran"
                        | "read"
                        | "viewed"
                        | "listed"
                        | "checked"
                        | "searched"
                        | "inspected"
                        | "resolved"
                )
            {
                return None;
            }
            let mut label = label.clone();
            if let Some(initial) = label.get_mut(..1) {
                initial.make_ascii_lowercase()
            }
            push(&mut groups, verb, label);
        }
    }
    if commands == 0 || (outcomes.is_empty() && group.explored == group.call_count) {
        return None;
    }
    let mut current = groups.first()?.text();
    if let Some(next) = groups.get(1) {
        current.push_str(if groups.len() == 2 { " and " } else { ", " });
        current.push_str(&next.text());
    }
    let more: usize = groups.iter().skip(2).map(|g| g.count).sum();
    if more > 0 {
        current.push_str(&format!(", {more} more"))
    }
    if groups[0].verb != "lookup"
        && let Some(initial) = current.get_mut(..1)
    {
        initial.make_ascii_uppercase()
    }
    Some(current.replace(char::is_control, " "))
}
