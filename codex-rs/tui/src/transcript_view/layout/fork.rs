use super::CellPresentation;
use super::Detail;
use super::HistoryCell;
use super::TextLayout;
use super::bidi;
use crate::history_cell::HookCell;
use crate::history_cell::InlineReasoning;
use ratatui::style::Color;

pub(super) fn reasoning(
    summaries: &[&InlineReasoning],
    width: u16,
    presentation: CellPresentation,
) -> TextLayout {
    if !presentation.disclosure {
        let lines = InlineReasoning::display_group(summaries, width);
        return TextLayout::new(bidi::session_lines(lines, presentation.bidi_layout), width);
    }
    let (arrow, lines) = if presentation.expanded {
        let body = InlineReasoning::body_lines(summaries, Detail::Result.body_width(width));
        ("▾", bidi::session_lines(body, presentation.bidi_layout))
    } else {
        ("▸", Vec::new())
    };
    let label = format!("{arrow} {}", InlineReasoning::heading(summaries));
    Detail::Result
        .layout(lines, Vec::new(), width)
        .with_disclosure_control_at(label, 0)
}

pub(super) fn blocked_hook(
    cell: &dyn HistoryCell,
    width: u16,
    presentation: CellPresentation,
) -> Option<TextLayout> {
    let label = cell.as_any().downcast_ref::<HookCell>()?.block_label()?;
    let (arrow, lines) = if presentation.expanded {
        let mut details = cell.expanded_hyperlink_lines(Detail::Result.body_width(width));
        // Hook output can specify its own foreground color on individual spans.
        for detail in &mut details {
            for span in &mut detail.line.spans {
                span.style = span.style.fg(Color::Red);
            }
        }
        ("▾", bidi::session_lines(details, presentation.bidi_layout))
    } else {
        ("▸", Vec::new())
    };
    Some(
        Detail::Result
            .layout(lines, Vec::new(), width)
            .with_block_disclosure(format!("{arrow} {label}")),
    )
}
