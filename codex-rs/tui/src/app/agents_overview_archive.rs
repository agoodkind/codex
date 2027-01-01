//! Reconcile archived history with live lifecycle events.
use super::App;
use codex_app_server_client::AppServerRequestHandle;
use codex_protocol::ThreadId;
use std::sync::PoisonError;

mod policy; // [ag]

impl App {
    pub(super) fn archive_agents_overview_thread(&mut self, id: ThreadId) {
        for archive in self.threads.overview.pending_archives.values_mut() {
            archive.restored.remove(&id);
        }
        let overview = &self.agents_overview;
        // A duplicate archive must not undo a subsequent deletion or move selection twice.
        if self.threads.overview.removed_threads.contains(&id) {
            return;
        }
        let saved = {
            let owner = self.backend_registry.owner(id);
            let state = overview
                .view_state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.threads.overview.archive_match(
                id,
                state
                    .history
                    .as_ref()
                    .is_some_and(|search| search.id == overview.search_id),
                owner == Some(self.selected_backend_id()),
                || {
                    owner
                        .and_then(|owner| self.backend_registry.request_handle(owner))
                        .is_some_and(|handle| !matches!(handle, AppServerRequestHandle::Cloud(_)))
                },
                &state.search,
            )
        };
        let unread = self.threads.overview.unread.contains(&id);
        self.remove_agents_overview_thread(id);
        let overview = &mut self.agents_overview;
        let refresh_pins = saved.is_some();
        self.threads.overview.record_archive(id, saved, unread);
        if let Some(search) = &mut overview
            .view_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .history
        {
            search.archive_changes.insert(id);
            // Active and archived indices are different projections of the saved order.
            search.cursor.refresh_pins |= refresh_pins;
        }
    }

    pub(super) fn unarchive_agents_overview_thread(&mut self, id: ThreadId) {
        let owner = self.backend_registry.owner(id);
        // A restored runtime cannot own a request from before its archive.
        let overview = &mut self.threads.overview;
        let source = id.to_string();
        self.threads
            .dynamic_tool_tasks
            .retain(|(backend, _), task| {
                task.source != source
                    || task.deferred.is_none()
                    || (owner != Some(*backend)
                        && !overview.archive_blocks_work(backend.thread(id)))
            });
        overview.restore_archive(id, owner);
        let overview = &mut self.agents_overview;
        overview.pin_refresh_requested = true;
        if let Some(search) = &mut overview
            .view_state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .history
        {
            search.archive_changes.insert(id);
        }
    }
}
