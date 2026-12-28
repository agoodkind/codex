//! [ag] Show each command's retained output without adjacent activity.
use super::ExecCell;
use crate::exec_command::strip_bash_lc_and_escape;
use crate::history_cell::ToolDetails;
use crate::history_cell::tool_lines;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_ansi_escape::ansi_escape_line;
use codex_utils_elapsed::format_duration;

pub(super) fn details(
    cell: &ExecCell,
    index: usize,
    width: u16,
    show_input: bool,
) -> Option<ToolDetails> {
    let call = cell.group.calls.get(index)?;
    let input = if show_input {
        let mut lines = tool_lines(&strip_bash_lc_and_escape(&call.command), width);
        if let Some(text) = &call.interaction_input {
            lines.extend(tool_lines(text, width));
        }
        lines
    } else {
        Vec::new()
    };
    let mut output = Vec::new();
    if let Some(value) = &call.output {
        output.extend(
            value
                .transcript_lines()
                .map(|line| HyperlinkLine::new(ansi_escape_line(line.as_ref()))),
        );
        if call.is_declined() {
            output.push("Declined".into());
        } else if let Some(elapsed) = call.duration
            && let Some(code) = value.exit_code
        {
            if output.is_empty() {
                output.push("(no output)".into());
            }
            output.push(format!("Exit {code} · {}", format_duration(elapsed)).into());
        }
    }
    if output.is_empty() {
        output.push("(running)".into());
    }
    Some(ToolDetails {
        input: Some(input),
        output,
    })
}
