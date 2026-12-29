//! Group visible thoughts at render time. Expanding a turn can reveal intervening tools.

use super::*;
use crate::history_cell::FinalMessageSeparator;

impl TranscriptView {
    fn hidden_between_thoughts(&self, cells: &[Arc<dyn HistoryCell>], index: usize) -> bool {
        let cell = &cells[index];
        crate::thread_transcript::is_hidden_activity_detail(cell)
            || (!cell.as_any().is::<FinalMessageSeparator>()
                && matches!(
                    self.turn_row(cells, index),
                    Some(turn_details::TurnRow::Hidden)
                ))
    }

    pub(in crate::transcript_view) fn continues_thoughts(
        &self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
    ) -> bool {
        (0..index)
            .rev()
            .find(|&i| !self.hidden_between_thoughts(cells, i))
            .is_some_and(|i| InlineReasoning::from_cell(cells[i].as_ref()).is_some())
    }

    pub(super) fn reasoning_layout(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        width: u16,
        full_content: bool,
    ) -> Option<Arc<TextLayout>> {
        if self.detailed || self.mode != HistoryRenderMode::Rich {
            return None;
        }
        let first = &cells[index];
        InlineReasoning::from_cell(first.as_ref())?;
        if self.continues_thoughts(cells, index) {
            return Some(Arc::new(TextLayout::new(Vec::new(), width)));
        }
        let mut last = index;
        for i in index + 1..cells.len() {
            if InlineReasoning::from_cell(cells[i].as_ref()).is_some() {
                last = i;
            } else if !self.hidden_between_thoughts(cells, i) {
                break;
            }
        }
        if last == index {
            return None;
        }

        // The first item owns the toggle. The last item determines whether the group is live.
        let mut presentation = self.activity_presentation(
            self.disclosure.control_ids(first.as_ref()),
            cells[last].as_ref(),
            full_content,
            self.mode,
        );
        presentation.separated = index > 0;
        Some(self.cache.get_with_members(
            first,
            &cells[index + 1..=last],
            width,
            presentation,
            || {
                let summaries = cells[index..=last]
                    .iter()
                    .filter_map(|cell| InlineReasoning::from_cell(cell.as_ref()))
                    .collect::<Vec<_>>();
                fork::reasoning(&summaries, width, presentation)
            },
        ))
    }
}
