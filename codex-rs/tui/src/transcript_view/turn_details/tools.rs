//! [ag] A group can contain several calls in one history cell.
use super::*;
use ratatui::text::Span;
use std::collections::HashSet;

pub(super) fn additional_ids(ids: &[String], start: usize, count: usize) -> Vec<String> {
    ids.iter()
        .skip(start + 1)
        .take(count.saturating_sub(1))
        .map(|id| format!("command:{id}"))
        .collect()
}

pub(super) fn uses_details(cell: &dyn HistoryCell) -> bool {
    cell.as_any().downcast_ref::<ExecCell>().is_none_or(|exec| {
        exec.is_exploring_cell()
            || exec.iter_calls().any(|call| {
                call.output
                    .as_ref()
                    .is_some_and(|o| o.activity.label.get().is_some())
            })
            || exec
                .iter_calls()
                .any(crate::exec_cell::ExecCall::is_unified_exec_interaction)
    })
}

fn command_line(prefix: &str, label: &str, links: &[(String, String)]) -> HyperlinkLine {
    let mut line = HyperlinkLine::from(prefix.to_owned());
    let mut rest = label;
    for (number, url) in links {
        let Some((left, right)) = rest.split_once(number) else {
            continue;
        };
        if right.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        line.push_span(left.to_owned().into(), None);
        line.push_span(Span::raw(number.clone()).bold().underlined(), Some(url));
        rest = right;
    }
    line.push_span(rest.to_owned().into(), None);
    line
}

impl TurnRow {
    fn calls(&self) -> impl Iterator<Item = &String> {
        let (first, more) = match self {
            Self::Tools(group) => (group.command.as_ref(), group.additional.as_slice()),
            Self::Member {
                command,
                additional,
                ..
            } => (command.as_ref(), additional.as_slice()),
            _ => (None, &[][..]),
        };
        first.into_iter().chain(more)
    }

    pub(in crate::transcript_view) fn owns_control(&self, id: &str) -> bool {
        let call = id.strip_prefix("input:").unwrap_or(id);
        self.calls().any(|candidate| candidate == call)
    }

    pub(in crate::transcript_view) fn open_controls(
        &self,
        opened: &HashSet<String>,
    ) -> HashSet<String> {
        self.calls()
            .flat_map(|id| [id.clone(), format!("input:{id}")])
            .filter(|id| opened.contains(id))
            .collect()
    }

    pub(super) fn tool_layout(
        &self,
        cell: &dyn HistoryCell,
        width: u16,
        expanded: bool,
        auxiliary: Vec<HyperlinkLine>,
        bidi_layout: bool,
        opened: &HashSet<String>,
    ) -> TextLayout {
        let group = match self {
            Self::Tools(group) => Some(group),
            _ => None,
        };
        let nested = self.first_command().is_some();
        let depth = if nested || group.is_none() {
            Detail::Nested
        } else {
            Detail::Result
        };
        let body_width = depth.body_width(width);
        let mut body = text::tools::ToolBody::default();
        let mut first = None;
        body.summary = group.and_then(|group| group.command_summary(true)).cloned();
        let mut header = group
            .filter(|_| body.summary.is_none())
            .map(|group| group.header("▾"))
            .unwrap_or_default();
        for (index, (key, label)) in self.calls().zip(cell.tool_call_labels()).enumerate() {
            let open = if index == 0 && !nested {
                expanded
            } else {
                opened.contains(key)
            };
            let arrow = if open { "▾" } else { "▸" };
            let shell = cell
                .as_any()
                .downcast_ref::<ExecCell>()
                .and_then(|exec| {
                    exec.iter_calls()
                        .filter(|c| !c.is_user_shell_command())
                        .nth(index)
                })
                .filter(|c| {
                    !c.is_unified_exec_interaction()
                        && c.output.as_ref().is_none_or(|o| o.exit_code.is_some())
                });
            let mark = self.marks().get(index);
            let state = mark.map(|m| m.state);
            let failed = state == Some(brief::State::Failed);
            let title = shell
                .and_then(|c| c.output.as_ref())
                .and_then(|o| o.activity.label.get())
                .cloned()
                .unwrap_or_else(|| match shell {
                    Some(call) if failed => {
                        crate::exec_command::strip_bash_lc_and_escape(&call.command)
                    }
                    _ => label,
                });
            let marker = state.map_or("", brief::State::mark);
            let label = title.replace(char::is_control, " ");
            let label = if let Some(target) = label.strip_prefix("Looked for files containing ")
                && Span::raw(label.as_str()).width() + 2 > usize::from(body_width)
            {
                format!("Searched for {target}")
            } else {
                label
            };
            let mut line = command_line(
                &format!("{arrow} {marker}"),
                &label,
                mark.map_or(&[][..], |m| m.links.as_slice()),
            );
            line.line = if failed {
                line.line.red()
            } else {
                line.line.dim()
            };
            if index != 0 {
                body.control(key.clone(), line);
            } else if nested {
                first = Some((key.clone(), line));
            } else if group.is_none() {
                header = HyperlinkLine::from("  ");
                header.line.style = line.line.style;
                brief::append(&mut header, line);
            }
            if !open {
                continue;
            }
            let input_id = format!("input:{key}");
            let show_input = opened.contains(&input_id);
            if let Some(call) = shell {
                if failed {
                    if let Some(details) = cell.tool_details(index, body_width, true) {
                        if let Some(input) = details.input
                            && (input.len() > 1
                                || !nested && group.is_some()
                                || title
                                    != crate::exec_command::strip_bash_lc_and_escape(&call.command))
                        {
                            body.append(input, bidi_layout);
                        }
                        body.append(details.output, bidi_layout);
                    }
                    continue;
                }
                let raw = crate::exec_command::strip_bash_lc_and_escape(&call.command);
                let hidden = call.duration.is_some()
                    && call.output.as_ref().is_some_and(|o| {
                        o.exit_code == Some(0)
                            && *o.activity.redundant.get_or_init(|| {
                                command_results::redundant(&title, o.aggregated_output())
                            })
                    });
                if hidden {
                    body.append(
                        crate::history_cell::tool_lines(&raw, body_width),
                        bidi_layout,
                    );
                    continue;
                }
                let arrow = if show_input { "▾" } else { "▸" };
                let mut lines =
                    crate::history_cell::tool_lines(&raw, body_width.saturating_sub(2)).into_iter();
                let command = lines.next().map(|l| l.line.to_string()).unwrap_or_default();
                body.control(
                    input_id,
                    HyperlinkLine::new(Line::from(format!("{arrow} {command}")).dim()),
                );
                body.append(lines.collect(), bidi_layout);
                if show_input && let Some(details) = cell.tool_details(index, body_width, false) {
                    body.append(details.output, bidi_layout)
                }
                continue;
            }
            let Some(details) = cell.tool_details(index, body_width, show_input) else {
                body.append(
                    vec![HyperlinkLine::from("(output unavailable)")],
                    bidi_layout,
                );
                continue;
            };
            if let Some(input) = details.input {
                let arrow = if show_input { "▾" } else { "▸" };
                body.control(
                    input_id,
                    HyperlinkLine::new(Line::from(format!("{arrow} Input")).dim()),
                );
                body.append(input, bidi_layout);
            }
            if details.output.is_empty() {
                body.append(
                    vec![HyperlinkLine::from(if cell.is_pending_tool() {
                        "(running)"
                    } else {
                        "(no output)"
                    })],
                    bidi_layout,
                );
            } else {
                body.append(details.output, bidi_layout);
            }
            for image in cell.tool_images(index) {
                body.image(image);
            }
        }
        body.layout(
            depth,
            auxiliary,
            width,
            first,
            header,
            group.is_some_and(|g| !g.summary.outcomes.is_empty()),
        )
    }
}
