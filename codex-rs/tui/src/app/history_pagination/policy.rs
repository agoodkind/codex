use super::*;
use crate::history_cell::UserHistoryCell;

pub(in crate::app) fn hidden_review_item_ids(turns: &[Turn]) -> HashSet<(&str, &str)> {
    let mut hidden = HashSet::new();
    let mut review_mode = false;
    for (index, turn) in turns.iter().enumerate() {
        let hidden_nested_review_turn = index
            .checked_sub(/*rhs*/ 1)
            .and_then(|previous| turns.get(previous))
            .is_some_and(|previous| {
                crate::app_backtrack::is_hidden_nested_review_turn(previous, turn)
            });
        for item in &turn.items {
            match &item.payload {
                ThreadItemPayload::EnteredReviewMode { .. } => review_mode = true,
                ThreadItemPayload::ExitedReviewMode { .. } => review_mode = false,
                ThreadItemPayload::UserMessage { .. }
                    if review_mode || hidden_nested_review_turn =>
                {
                    hidden.insert((turn.id.as_str(), item.id()));
                }
                _ => {}
            }
        }
    }
    hidden
}

/// Preserve events received while the request was in flight and deduplicate overlapping pages.
pub(in crate::app) fn merge_older_turns(current_turns: &mut Vec<Turn>, mut older_turns: Vec<Turn>) {
    older_turns.retain_mut(|turn| {
        let Some(current) = current_turns
            .iter_mut()
            .find(|current| current.id == turn.id)
        else {
            return true;
        };
        let items = std::mem::take(&mut turn.items)
            .into_iter()
            .filter(|item| !current.items.iter().any(|known| known.id() == item.id()))
            .collect::<Vec<_>>();
        if current.items_view == codex_app_server_protocol::TurnItemsView::NotLoaded {
            current.items_view = turn.items_view;
        }
        current.items.splice(0..0, items);
        false
    });
    current_turns.splice(0..0, older_turns);
}

pub(super) fn page_params(
    thread_id: ThreadId,
    cursor: &str,
    check: Option<&str>,
) -> codex_app_server_protocol::ThreadItemsListParams {
    let mut params = thread_items_page_params(
        thread_id,
        check,
        Some(cursor.to_owned()),
        HISTORY_ITEM_PAGE_LIMIT,
    );
    if check.is_some() {
        params.cursor = None;
        params.limit = Some(1);
        params.sort_direction = Some(codex_app_server_protocol::SortDirection::Asc);
    }
    params
}

/// Match repeated user messages from newest to oldest so identical visible prompts stay distinct.
pub(super) fn hidden_transcript_indices(
    cells: &[Arc<dyn HistoryCell>],
    mut persisted_user_cells: Vec<(bool, Arc<dyn HistoryCell>)>,
) -> Vec<usize> {
    let mut indices = Vec::new();
    for (index, cell) in cells.iter().enumerate().rev() {
        let Some(user_cell) = cell.as_any().downcast_ref::<UserHistoryCell>() else {
            continue;
        };
        let Some(position) = persisted_user_cells.iter().rposition(|(_, projected)| {
            projected
                .as_any()
                .downcast_ref::<UserHistoryCell>()
                .is_some_and(|projected| {
                    projected.message == user_cell.message
                        && projected.text_elements == user_cell.text_elements
                        && projected.local_image_paths == user_cell.local_image_paths
                        && projected.remote_image_urls == user_cell.remote_image_urls
                })
        }) else {
            continue;
        };
        if persisted_user_cells[position].0 {
            indices.push(index);
        }
        persisted_user_cells.truncate(position);
    }
    indices
}

/// Removing the selected prompt cancels browsing. Earlier visible removals shift its ordinal.
pub(super) fn selection_after_removal(
    cells: &[Arc<dyn HistoryCell>],
    ordinal: usize,
    removed: &[usize],
) -> Option<usize> {
    let Some(selected) = crate::app_backtrack::nth_user_position(cells, ordinal) else {
        return Some(ordinal);
    };
    if removed.contains(&selected) {
        return None;
    }
    let earlier = removed
        .iter()
        .filter(|&&index| {
            index < selected
                && crate::app_backtrack::user_count(std::slice::from_ref(&cells[index])) != 0
        })
        .count();
    Some(ordinal.saturating_sub(earlier))
}
