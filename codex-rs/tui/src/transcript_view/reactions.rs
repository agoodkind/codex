//! Paint reactions after the transcript lays out both sides of the prompt edge.

use super::HistoryRenderMode;
use super::TranscriptView;
use crate::history_cell::HistoryCell;
use ratatui::buffer::Buffer;
use std::sync::Arc;

impl TranscriptView {
    pub(super) fn paint_reactions(
        &mut self,
        #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] bottom: u16,
        buf: &mut Buffer,
        cells: &[Arc<dyn HistoryCell>],
    ) {
        if self.mode == HistoryRenderMode::Rich {
            for (row_area, visible) in self.rows_area.rows().zip(&self.visible) {
                if visible.row + 1 != visible.layout.row_count() {
                    continue;
                }
                let Some(cell) = cells.get(visible.index) else {
                    continue;
                };
                #[cfg(target_os = "macos")]
                if self
                    .reaction_images
                    .paint(cell.as_ref(), row_area, bottom, buf)
                {
                    continue;
                }
                crate::history_cell::reactions::render_edge(cell.as_ref(), row_area, buf);
            }
        }
    }
}
