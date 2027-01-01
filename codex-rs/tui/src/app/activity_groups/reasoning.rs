use crate::history_cell::HistoryCell;
use crate::history_cell::InlineReasoning;
use std::sync::Arc;
use uuid::Uuid;

/// A completed summary may retain its position for rendering, but cannot accept another delta.
pub(super) fn reserved_index(cells: &[Arc<dyn HistoryCell>], position: Uuid) -> Option<usize> {
    cells.iter().rposition(|entry| {
        entry
            .as_any()
            .downcast_ref::<InlineReasoning>()
            .is_some_and(|summary| summary.position == Some(position))
    })
}
