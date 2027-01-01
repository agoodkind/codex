use crate::app::agents_overview::OverviewThreads;
use crate::app::agents_overview_discovery::is_overview_root;
use crate::app::agents_overview_discovery::matches_query;
use crate::backend_id::BackendId;
use codex_app_server_protocol::Thread;
use codex_app_server_protocol::ThreadStatus;
use codex_protocol::ThreadId;

impl OverviewThreads {
    pub(super) fn archive_match(
        &self,
        id: ThreadId,
        current_search: bool,
        selected_owner: bool,
        local_history: impl FnOnce() -> bool,
        query: &str,
    ) -> Option<Thread> {
        if !current_search || !selected_owner || !local_history() {
            return None;
        }
        self.listed(id)
            .filter(|thread| {
                is_overview_root(thread) && matches_query(thread, &query.to_lowercase())
            })
            .cloned()
    }

    pub(super) fn record_archive(&mut self, id: ThreadId, saved: Option<Thread>, unread: bool) {
        self.archived_threads.insert(id);
        if let Some(mut thread) = saved {
            thread.status = ThreadStatus::NotLoaded;
            self.search_matches.insert(id, thread);
            if unread {
                self.unread.insert(id);
            }
        }
    }

    pub(super) fn restore_archive(&mut self, id: ThreadId, owner: Option<BackendId>) {
        for (key, archive) in &mut self.pending_archives {
            if owner == Some(key.backend_id) || archive.protects(&id) {
                archive.restored.insert(id);
            }
        }
        self.removed_threads.remove(&id);
        self.archived_threads.remove(&id);
        if let Some(thread) = self.search_matches.remove(&id) {
            self.threads.insert(id, Some(thread));
        }
        self.archived_pins.retain(|pin| *pin != id);
        self.refresh_thread_ids.insert(id);
    }
}

#[cfg(test)]
mod tests;
