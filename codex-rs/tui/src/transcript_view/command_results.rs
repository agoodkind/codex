//! [ag] Adapt transcript calls and terminal output to the command result parser.
use crate::exec_cell::ExecCall;
use crate::exec_cell::command_output_line;
use crate::exec_cell::plain_output_text;
pub(super) use codex_command_results::Kind;
pub(super) use codex_command_results::Outcome;
pub(super) use codex_command_results::Part;
use codex_protocol::parse_command::ParsedCommand;
use std::borrow::Cow;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Turn {
    parser: codex_command_results::Turn,
}

impl Turn {
    // The transcript visits newer cells first. Index explicit branch information
    // before rendering so an earlier lookup can identify a later push.
    pub(in crate::transcript_view) fn with_lookups<'a>(
        calls: impl Iterator<Item = &'a ExecCall>,
    ) -> Self {
        let mut turn = Self::default();
        for call in calls {
            if !call.is_user_shell_command()
                && call.command.iter().any(|arg| arg.contains("view"))
                && call
                    .output
                    .as_ref()
                    .is_some_and(|o| o.aggregated_output().contains("\"headRefName\""))
            {
                turn.detect(call);
            }
        }
        // Only subsequent confirmations can establish that a silent merge succeeded.
        turn.parser.finish_indexing();
        turn
    }

    pub(super) fn detect(&mut self, call: &ExecCall) -> Vec<Outcome> {
        if call.duration.is_none() {
            return running_make(call).into_iter().collect();
        }
        let Some(output) = &call.output else {
            return Vec::new();
        };
        let Some(exit) = output.exit_code else {
            return Vec::new();
        };
        let mut results = self.parser.detect(
            &call.command,
            output.aggregated_output(),
            output.git_branch.as_deref(),
            exit,
            plain_line,
        );
        if exit != 0
            && results.is_empty()
            && !call.is_unified_exec_interaction()
            && let Some(attempt) =
                codex_command_results::attempt(&call.command, exit, output.aggregated_output())
        {
            results.push(attempt);
        }
        if exit == 0 && results.is_empty() && !call.is_unified_exec_interaction() {
            let activity = match call.parsed.as_slice() {
                [ParsedCommand::ListFiles { .. }] => {
                    codex_command_results::listing(&call.command, output.activity.cwd.as_deref())
                }
                parsed
                    if parsed
                        .iter()
                        .all(|p| matches!(p, ParsedCommand::Unknown { .. })) =>
                {
                    codex_command_results::activity(&call.command)
                }
                _ => None,
            };
            results.extend(activity);
        }
        if codex_command_results::brief::State::shell(true, Some(exit), &results)
            == codex_command_results::brief::State::Failed
            && !call.is_unified_exec_interaction()
            && results.len() <= 1
        {
            if let Some(title) = action_label(call) {
                output.activity.label.get_or_init(|| title);
            }
        } else if !results.is_empty() {
            output
                .activity
                .label
                .get_or_init(|| results.iter().map(label).collect::<Vec<_>>().join(", "));
        }
        results
    }
}

// An action can have a useful target even when the command never produces a result.
fn action_label(call: &ExecCall) -> Option<String> {
    match call.parsed.as_slice() {
        [
            ParsedCommand::ListFiles {
                path: Some(path), ..
            },
        ] => return Some(format!("List files in {path}")),
        [
            ParsedCommand::Search {
                query: Some(query),
                path,
                ..
            },
        ] => {
            let scope = path
                .as_ref()
                .map(|p| format!(" in {p}"))
                .unwrap_or_default();
            return Some(format!("Search for {query}{scope}"));
        }
        _ => {}
    }
    if let Some(action) = codex_command_results::action_target(&call.command) {
        return Some(label(&action));
    }
    if let [ParsedCommand::Read { name, .. }] = call.parsed.as_slice() {
        return Some(format!("Read {name}"));
    }
    None
}

pub(super) fn label(op: &Outcome) -> String {
    let mut title = op.verb.to_owned();
    if !title.is_empty() && !op.parts.is_empty() {
        title.push(' ')
    }
    for part in &op.parts {
        title.push_str(match part {
            Part::Text(t) => t,
            Part::Name(t) | Part::Link(t, _) | Part::Directory(t, _) => t,
        });
    }
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase()
    }
    title
}

pub(super) fn redundant(label: &str, output: &str) -> bool {
    let output = output.trim();
    if output.is_empty() {
        return true;
    }
    if output.contains(['\n', '\r']) {
        return false;
    }
    let line = plain_line(output);
    let text = line.trim();
    if text == label {
        return true;
    }
    for quote in ['\'', '"'] {
        if let Some((prefix, rest)) = text.split_once(quote)
            && prefix.ends_with(' ')
            && let Some(value) = rest.strip_suffix(quote)
            && !value.contains(quote)
            && label.strip_prefix(prefix) == Some(value)
        {
            return true;
        }
    }
    false
}

pub(super) fn running_make(call: &ExecCall) -> Option<Outcome> {
    if call.is_user_shell_command() || call.duration.is_some() {
        return None;
    }
    codex_command_results::running_make(&call.command)
}

fn plain_line(raw: &str) -> Cow<'_, str> {
    let line = command_output_line(raw);
    if line.contains('\x1b') {
        Cow::Owned(plain_output_text(line.into_owned()))
    } else {
        line
    }
}
