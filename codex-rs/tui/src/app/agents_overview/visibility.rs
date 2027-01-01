use super::OverviewThreads;
use super::Status;
use super::Thread;
use super::ThreadId;
use super::is_overview_root;

pub(in crate::app) fn has_task_status(status: &Status) -> bool {
    matches!(status, Status::Active { .. } | Status::SystemError)
}

pub(in crate::app) fn has_task_content(thread: &Thread) -> bool {
    !thread.preview.trim().is_empty()
        || !thread.name.as_deref().unwrap_or_default().trim().is_empty()
        || !thread.turns.is_empty()
        || thread.forked_from_id.is_some()
        || thread.section.is_some()
        || has_task_status(&thread.status)
}

impl OverviewThreads {
    // Loaded sessions also include other windows' empty editors.
    pub(in crate::app) fn should_retain(&self, id: ThreadId, thread: &Thread) -> bool {
        !is_overview_root(thread)
            || has_task_content(thread)
            || self.established_tasks.contains(&id)
            || self.threads.contains_key(&id)
            || self.blank_sessions.contains_key(&id)
    }

    pub(in crate::app) fn update_draft(&mut self, id: ThreadId, has_draft: bool) -> bool {
        if has_draft && !self.established_tasks.contains(&id) {
            self.draft_tasks.insert(id)
        } else {
            self.draft_tasks.remove(&id)
        }
    }
}

pub(super) enum Draft {
    Current(bool),
    Saved(bool),
}

pub(super) struct RowState {
    pub(super) archived: bool,
    pub(super) search_match: bool,
}

impl OverviewThreads {
    pub(super) fn row_state(
        &self,
        id: ThreadId,
        thread: &Thread,
        draft: Draft,
        voice: bool,
        pinned: impl FnOnce() -> bool,
        children: impl FnOnce() -> bool,
    ) -> Option<RowState> {
        let has_draft = match draft {
            Draft::Current(editing) => editing,
            Draft::Saved(saved) => saved || self.draft_tasks.contains(&id),
        };
        let visible = has_task_content(thread)
            || self.established_tasks.contains(&id)
            || pinned()
            || has_draft
            || voice
            || children();
        if !visible || self.hidden_threads.contains(&id) {
            return None;
        }
        let search_match = self.search_matches.contains_key(&id);
        Some(RowState {
            archived: search_match && self.archived_threads.contains(&id),
            search_match,
        })
    }
}

#[cfg(test)]
mod tests;
