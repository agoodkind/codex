use super::CellPresentation;
use super::Detail;
use super::HistoryCell;
use super::TextLayout;
use super::bidi;
use crate::history_cell::HookCell;
use ratatui::style::Color;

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
