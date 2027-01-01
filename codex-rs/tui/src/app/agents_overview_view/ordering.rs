use super::AgentsOverviewGrouping;
use super::AgentsOverviewProjectGroup;
use super::AgentsOverviewRow;
use super::AgentsOverviewViewState;
use super::model_name;
use crate::app::agents_overview_discovery::matches_query;
use codex_protocol::ThreadId;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;

pub(in crate::app) fn pin_ranks(
    active: impl Iterator<Item = ThreadId>,
    archived_pins: &[ThreadId],
    archived_threads: &HashSet<ThreadId>,
) -> HashMap<ThreadId, usize> {
    let mut ranks = HashMap::new();
    for (rank, id) in active.enumerate() {
        ranks.entry(id).or_insert(rank);
    }
    for (rank, id) in archived_pins.iter().enumerate() {
        if archived_threads.contains(id) {
            ranks.insert(*id, rank);
        }
    }
    ranks
}

pub(super) struct Rows<'a> {
    pub(super) rows: &'a [AgentsOverviewRow],
    pub(super) project_groups: &'a [AgentsOverviewProjectGroup],
    pub(super) directory_group_keys: &'a [PathBuf],
    pub(super) pinned_thread_ranks: &'a HashMap<ThreadId, usize>,
}

impl Rows<'_> {
    pub(super) fn visible_indices(&self, state: &AgentsOverviewViewState) -> Vec<usize> {
        let search = state.search.to_lowercase();
        let (mut pinned, mut visible): (Vec<_>, Vec<_>) = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                (state.rename_target == Some(row.thread_id)
                    || (state.includes_row(row)
                        && (search.is_empty() || matches_query(&row.thread, &search))
                        && state.includes_status(row.group)))
                .then_some(index)
            })
            .partition(|index| {
                self.pinned_thread_ranks
                    .contains_key(&self.rows[*index].thread_id)
            });
        pinned.sort_by_key(|index| self.pinned_thread_ranks[&self.rows[*index].thread_id]);
        let sort = if state.searching {
            state.effective_search_sort()
        } else {
            super::HistorySort::Updated
        };
        let order_key = |index: usize| sort.order_key(&self.rows[index].thread, &search);
        match state.grouping {
            AgentsOverviewGrouping::Project => visible
                .sort_by_cached_key(|index| (&self.project_groups[*index].key, order_key(*index))),
            AgentsOverviewGrouping::Directory => visible.sort_by_cached_key(|index| {
                (&self.directory_group_keys[*index], order_key(*index))
            }),
            AgentsOverviewGrouping::Status => {
                if state.searching {
                    visible.sort_by_cached_key(|index| order_key(*index));
                }
                pinned.extend(visible);
                // Stable grouping preserves pin order, then the supplied newest-first order.
                pinned.sort_by_key(|&index| {
                    let row = &self.rows[index];
                    (
                        row.archived,
                        row.archived && !self.pinned_thread_ranks.contains_key(&row.thread_id),
                        row.group,
                    )
                });
                return pinned;
            }
            AgentsOverviewGrouping::Model => visible.sort_by_cached_key(|index| {
                (model_name(&self.rows[*index].thread), order_key(*index))
            }),
        }
        pinned.extend(visible);
        if state.searching {
            pinned.sort_by_key(|&index| self.rows[index].archived);
        }
        pinned
    }
}

#[cfg(test)]
mod tests;
