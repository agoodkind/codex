//! [ag] Remember explicit choices across revisions of a reasoning summary.

use super::*;
use crate::history_cell::InlineReasoning;
use codex_config::types::InlineReasoningMode;

// [ag] Resolve explicit choices before inspecting later transcript cells.
mod expansion;

#[derive(Default)]
pub(super) struct ReasoningDisclosure {
    mode: InlineReasoningMode,
    toggled: HashSet<String>,
}

fn reasoning_id(ids: &[String]) -> Option<&String> {
    ids.first().filter(|id| id.starts_with("reasoning:"))
}

impl Disclosure {
    pub(in crate::transcript_view) fn control_ids(&self, cell: &dyn HistoryCell) -> Vec<String> {
        let ids = cell.activity_ids();
        if self.reasoning.mode == InlineReasoningMode::AlwaysExpanded
            && reasoning_id(&ids).is_some()
        {
            return Vec::new();
        }
        ids
    }

    pub(in crate::transcript_view) fn apply_reasoning_default(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        last: usize,
        ids: &[String],
    ) {
        let Some(id) = reasoning_id(ids) else {
            return;
        };
        let Some(open) = expansion::default_for(
            self.reasoning.mode,
            self.reasoning.toggled.contains(id),
            || cells[last].as_any().is::<InlineReasoning>(),
            || {
                cells[last + 1..]
                    .iter()
                    .any(|cell| InlineReasoning::from_cell(cell.as_ref()).is_some())
            },
        ) else {
            return;
        };
        if open {
            self.expanded.insert(id.clone());
        } else {
            self.expanded.remove(id);
        }
    }
}

impl TranscriptView {
    pub(crate) fn set_inline_reasoning_mode(&mut self, mode: InlineReasoningMode) {
        if self.disclosure.reasoning.mode == mode {
            return;
        }
        self.disclosure.reasoning.mode = mode;
        self.disclosure.reasoning.toggled.clear();
        self.disclosure
            .expanded
            .retain(|id| !id.starts_with("reasoning:"));
        if let Some((_, ids)) = &self.disclosure.focused
            && reasoning_id(ids).is_some()
        {
            self.clear_activity_focus();
        }
        self.cache.clear();
    }

    pub(super) fn reasoning_toggle(&mut self, ids: &[String]) {
        if let Some(id) = reasoning_id(ids) {
            self.disclosure.reasoning.toggled.insert(id.clone());
        }
    }
}
