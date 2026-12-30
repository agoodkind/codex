//! [ag] Adapt transcript calls and terminal output to the command result parser.
use crate::exec_cell::ExecCall;
use crate::exec_cell::command_output_line;
use crate::exec_cell::plain_output_text;
pub(super) use codex_command_results::Kind;
pub(super) use codex_command_results::Outcome;
pub(super) use codex_command_results::Part;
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
        self.parser.detect(
            &call.command,
            output.aggregated_output(),
            output.git_branch.as_deref(),
            exit,
            plain_line,
        )
    }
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
