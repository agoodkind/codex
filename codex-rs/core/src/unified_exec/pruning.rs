//! [ag] Choose a terminal to evict using process state and last use.

use std::cmp::Reverse;
use std::collections::HashSet;

#[cfg(test)]
mod tests;

pub(super) fn process_id_to_prune_from_meta<Recency: Copy + Ord>(
    meta: &[(i32, Recency, bool)],
) -> Option<i32> {
    if meta.is_empty() {
        return None;
    }

    let mut by_recency = meta.to_vec();
    by_recency.sort_by_key(|(_, last_used, _)| Reverse(*last_used));
    let protected: HashSet<i32> = by_recency
        .iter()
        .take(8)
        .map(|(process_id, _, _)| *process_id)
        .collect();

    let mut lru = meta.to_vec();
    lru.sort_by_key(|(_, last_used, _)| *last_used);

    if let Some((process_id, _, _)) = lru
        .iter()
        .find(|(process_id, _, exited)| !protected.contains(process_id) && *exited)
    {
        return Some(*process_id);
    }

    lru.into_iter()
        .find(|(process_id, _, _)| !protected.contains(process_id))
        .map(|(process_id, _, _)| process_id)
}
