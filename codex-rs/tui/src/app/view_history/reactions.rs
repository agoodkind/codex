//! [ag] Keep each reaction in the conversation that submitted its prompt.

use super::ConsolidationScrollbackReflow;
use super::HistoryOutput;
use super::Overlay;
use super::StreamOutcome;
use super::ThreadView;
use crate::history_cell::HistoryCell;
use crate::history_cell::UserHistoryCell;
use crate::history_cell::reactions::Reaction;
use codex_app_server_protocol::Turn;
use std::collections::HashMap;
use std::sync::Arc;

impl ThreadView {
    pub(super) fn react_to_prompt(
        &mut self,
        output: &mut HistoryOutput<'_>,
        reaction: Reaction,
    ) -> StreamOutcome {
        let Some((index, prompt)) = reaction.target(&self.transcript_cells) else {
            return StreamOutcome::default();
        };
        let Some(updated) = prompt.with_reaction(reaction.emoji) else {
            return StreamOutcome::default();
        };
        let range = index..index + 1;
        self.native_history
            .consolidate(&self.transcript_cells[range.clone()], &updated);
        self.transcript_view
            .replace_range(&self.transcript_cells, range.clone(), &updated);
        if let Some(Overlay::Transcript(overlay)) = output.overlay.as_deref_mut() {
            overlay.regroup_cells(range, updated.clone());
        }
        self.transcript_cells[index] = updated;
        output.redraw = true;
        StreamOutcome {
            reflow: output
                .native_width
                .map(|_| ConsolidationScrollbackReflow::Required),
            finalizes: false,
        }
    }

    // A page can split a prompt from its reaction. The merged turns include both pages.
    pub(in crate::app) fn restore_page_reactions(
        cells: &mut [Arc<dyn HistoryCell>],
        turns: &[Turn],
    ) {
        let reactions: HashMap<_, _> = turns
            .iter()
            .flat_map(Turn::item_payloads)
            .filter_map(Reaction::from_item)
            .map(|reaction| (reaction.client_id, reaction.emoji))
            .collect();
        if reactions.is_empty() {
            return;
        }
        for cell in cells {
            if let Some(prompt) = cell.as_any().downcast_ref::<UserHistoryCell>()
                && let Some(id) = prompt.cloud_prompt_id()
                && let Some(&emoji) = reactions.get(id)
                && let Some(updated) = prompt.with_reaction(emoji)
            {
                *cell = updated;
            }
        }
    }
}
