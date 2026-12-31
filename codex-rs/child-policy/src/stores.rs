//! [ag] Preserve each child's Code Mode values until the resumed session starts.

use codex_protocol::ThreadId;
use codex_protocol::protocol::SessionSource;
use std::collections::HashMap;

#[cfg(test)]
mod tests;

/// Other trees do not own this child's values.
pub fn has_loaded_root<'a, Tree: Eq>(
    child_tree: Tree,
    mut loaded: impl Iterator<Item = (Tree, &'a SessionSource)>,
) -> bool {
    loaded.any(|(tree, source)| tree == child_tree && !source.is_non_root_agent())
}

#[derive(Default)]
pub struct RetainedStores {
    stores: HashMap<ThreadId, Vec<u8>>,
}

/// Dropping an unfinished resume leaves its values available for a retry.
#[must_use]
pub struct PendingResume(ThreadId);

impl RetainedStores {
    pub fn retain(&mut self, stores: HashMap<ThreadId, Vec<u8>>) {
        self.stores.extend(stores);
    }

    pub fn snapshot(&self) -> HashMap<ThreadId, Vec<u8>> {
        self.stores.clone()
    }

    pub fn acknowledges(&self, child: ThreadId, current: &[u8]) -> bool {
        self.stores
            .get(&child)
            .is_some_and(|store| store == current)
    }

    pub fn begin_resume(&self, child: ThreadId) -> (PendingResume, Option<Vec<u8>>) {
        (PendingResume(child), self.stores.get(&child).cloned())
    }

    pub fn finish_resume(&mut self, resume: PendingResume) {
        self.stores.remove(&resume.0);
    }
}
