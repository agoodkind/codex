use super::AgentsOverviewDiscovery;
use super::FirstPage;
use super::SourcePage;
use super::listed_threads;
use super::policy::HistorySort;
use super::policy::is_overview_root;
use codex_app_server_protocol::Thread;
use codex_app_server_protocol::ThreadListResponse;
use codex_app_server_protocol::ThreadSortKey;
use codex_protocol::ThreadId;
use std::collections::HashSet;

pub(super) fn next_pin_page(
    seen: &mut HashSet<String>,
    next: Option<String>,
) -> Result<Option<String>, String> {
    if let Some(cursor) = &next
        && !seen.insert(cursor.clone())
    {
        return Err("Pinned history returned a repeated cursor".to_string());
    }
    Ok(next)
}

pub(super) fn deduplicate(rows: &mut Vec<(Thread, bool)>) {
    let mut seen = HashSet::new();
    rows.retain(|(thread, _)| ThreadId::from_string(&thread.id).is_ok_and(|id| seen.insert(id)));
}

impl AgentsOverviewDiscovery {
    pub(super) fn drain_batch(
        &mut self,
        limit: usize,
        search_sort: Option<HistorySort>,
    ) -> Vec<(Thread, bool)> {
        let timestamp = |thread: &Thread| match search_sort {
            Some(sort) => sort.timestamp(thread),
            None => thread.recency_at.unwrap_or(thread.updated_at),
        };

        let mut rows = Vec::new();
        for _ in 0..limit {
            let next = self
                .sources
                .iter()
                .enumerate()
                .filter_map(|(index, source)| {
                    source.rows.front().map(|(thread, _)| (index, thread))
                })
                .max_by(|(_, left), (_, right)| {
                    timestamp(left)
                        .cmp(&timestamp(right))
                        .then_with(|| left.id.cmp(&right.id))
                })
                .map(|(index, _)| index);
            let Some(index) = next else { break };
            if let Some(row) = self.sources[index].rows.pop_front() {
                rows.push(row);
            }
        }

        rows
    }
}

impl SourcePage {
    pub(super) fn refresh(&mut self, fresh: Self, rows: &[(Thread, bool)]) {
        if fresh.cursor.is_none() && !fresh.exhausted {
            return; // This source failed. Keep its saved position.
        }
        // An unchanged continuation also handles ties in second-resolution timestamps.
        let overlaps = self.sort_key == fresh.sort_key
            && self
                .first_page
                .as_ref()
                .zip(fresh.first_page.as_ref())
                .is_some_and(|(old, new)| {
                    new.oldest < old.newest
                        || (new.oldest == old.oldest
                            && new.continuation.is_some()
                            && new.continuation == old.continuation)
                });
        if overlaps && !fresh.exhausted {
            self.rows
                .retain(|(thread, _)| !rows.iter().any(|(row, _)| row.id == thread.id));
            self.first_page = fresh.first_page;
        } else {
            // Without overlap, the fresh cursor can reach tasks ahead of saved history.
            *self = fresh;
        }
    }

    pub(super) fn retry_with_updated_order(&mut self, code: i64, message: &str) -> bool {
        if self.sort_key != ThreadSortKey::RecencyAt
            || !matches!(code, -32600 | -32602)
            || !message.contains("recency_at")
        {
            return false;
        }
        self.sort_key = ThreadSortKey::UpdatedAt;
        self.cursor = None;
        true
    }

    pub(super) fn accept(&mut self, page: ThreadListResponse, cloud: bool) -> bool {
        if page.next_cursor.is_some() && page.next_cursor == self.cursor {
            return false;
        }
        if self.cursor.is_none()
            && !cloud
            && let Some((first, last)) = page.data.first().zip(page.data.last())
        {
            let timestamp = |row: &Thread| match self.sort_key {
                ThreadSortKey::RecencyAt => row.recency_at.unwrap_or(row.updated_at),
                ThreadSortKey::UpdatedAt | ThreadSortKey::SectionPosition => row.updated_at,
                ThreadSortKey::CreatedAt => row.created_at,
            };
            self.first_page = Some(FirstPage {
                newest: timestamp(first),
                oldest: timestamp(last),
                continuation: page
                    .next_cursor
                    .clone()
                    .map(|cursor| (cursor, last.id.clone())),
            });
        }
        self.exhausted = page.next_cursor.is_none();
        self.cursor = page.next_cursor.clone();
        self.rows
            .extend(listed_threads(page).filter(|(thread, _)| is_overview_root(thread)));
        true
    }
}

#[cfg(test)]
mod tests;
