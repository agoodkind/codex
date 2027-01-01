//! [ag] Fork additions to `search`.

use super::*;

impl crate::cli_restart::ReadingPosition {
    pub(in crate::transcript_view) fn capture(
        view: &TranscriptView,
        cells: &[Arc<dyn HistoryCell>],
        anchor: Anchor,
    ) -> Option<Self> {
        let index = view.resolve(cells, anchor);
        let snapshot = view.snapshot_cells();
        let cell = snapshot.as_deref().unwrap_or(cells).get(index)?;
        let activity = cell.activity_ids().into_iter().next();
        let lines = if activity.is_some() {
            vec![]
        } else {
            cell.raw_lines().iter().map(ToString::to_string).collect()
        };
        Some(Self {
            activity,
            lines,
            index,
            offset: anchor.offset,
            row_bias: anchor.row_bias,
        })
    }

    pub(in crate::transcript_view) fn resolve(
        &self,
        cells: &[Arc<dyn HistoryCell>],
    ) -> Option<Anchor> {
        let matches = |cell: &Arc<dyn HistoryCell>| match self.activity.as_ref() {
            Some(id) => cell.activity_ids().contains(id),
            None => cell
                .raw_lines()
                .iter()
                .map(ToString::to_string)
                .eq(self.lines.iter().cloned()),
        };
        let index = if cells.get(self.index).is_some_and(matches) {
            self.index
        } else {
            cells.iter().position(matches)?
        };
        Some(Anchor {
            index,
            key: EntryKey::cell(&cells[index]),
            offset: self.offset,
            row_bias: self.row_bias,
        })
    }
}

impl TranscriptView {
    pub(crate) fn restart_transcript(
        &self,
        cells: &[Arc<dyn HistoryCell>],
    ) -> crate::cli_restart::Transcript {
        let save = |anchor| crate::cli_restart::ReadingPosition::capture(self, cells, anchor);
        let position = match self.position {
            Position::Latest => None,
            Position::Reading(anchor) => save(anchor),
        };
        let search = self.search.is_active().then(|| crate::cli_restart::Find {
            query: self.search.editor.text().to_string(),
            cursor: self.search.editor.cursor(),
            editing: self.is_search_editing(),
            selected: self.search.current.as_ref().and_then(|found| {
                save(Anchor {
                    offset: found.end,
                    ..found.anchor
                })
            }),
        });
        crate::cli_restart::Transcript {
            detailed: self.detailed,
            position,
            search,
            unreadable: None,
        }
    }
}
