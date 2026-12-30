//! [ag] A group can contain several calls in one history cell.
use super::*;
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
            || exec
                .iter_calls()
                .any(crate::exec_cell::ExecCall::is_unified_exec_interaction)
    })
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
        let mut header = group.map(|group| group.header("▾")).unwrap_or_default();
        for (index, (key, label)) in self.calls().zip(cell.tool_call_labels()).enumerate() {
            let open = if index == 0 && !nested {
                expanded
            } else {
                opened.contains(key)
            };
            let arrow = if open { "▾" } else { "▸" };
            let label = format!("{arrow} {}", label.replace(char::is_control, " "));
            if index != 0 {
                body.control(key.clone(), label);
            } else if nested {
                first = Some((key.clone(), label));
            } else if group.is_none() {
                header = format!("  {label}").into();
            }
            if !open {
                continue;
            }
            let input_id = format!("input:{key}");
            let show_input = opened.contains(&input_id);
            let Some(details) = cell.tool_details(index, body_width, show_input) else {
                body.append(
                    vec![HyperlinkLine::from("(output unavailable)")],
                    bidi_layout,
                );
                continue;
            };
            if let Some(input) = details.input {
                let arrow = if show_input { "▾" } else { "▸" };
                body.control(input_id, format!("{arrow} Input"));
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
