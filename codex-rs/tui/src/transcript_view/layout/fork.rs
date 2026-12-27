use super::CellPresentation;
use super::HistoryCell;
use super::TextLayout;
use super::bidi;
use crate::history_cell::HookCell;

pub(super) fn blocked_hook(
    cell: &dyn HistoryCell,
    width: u16,
    presentation: CellPresentation,
) -> Option<TextLayout> {
    let label = cell.as_any().downcast_ref::<HookCell>()?.block_label()?;
    let (arrow, lines) = if presentation.expanded {
        (
            "▾",
            bidi::session_lines(
                cell.expanded_hyperlink_lines(width),
                presentation.bidi_layout,
            ),
        )
    } else {
        ("▸", Vec::new())
    };
    Some(TextLayout::new(lines, width).with_block_disclosure(format!("{arrow} {label}")))
}
