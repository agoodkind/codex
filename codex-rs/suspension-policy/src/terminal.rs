//! [ag] Preserve completed commands until their last unread output transfers to a new server.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Weak;

#[cfg(test)]
mod tests;

// The private socket frames each completed terminal separately.
const MAX_COMMAND_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Terminal {
    pub exited: bool,
    pub exit_published: bool,
    pub output_closed: bool,
    pub initial_call_active: bool,
    pub network_approval: bool,
}

impl Terminal {
    pub fn can_transfer(self) -> bool {
        self.exited
            && self.exit_published
            && self.output_closed
            && !self.initial_call_active
            && !self.network_approval
    }
}

pub fn valid_frame(bytes: usize) -> bool {
    bytes <= MAX_COMMAND_BYTES
}

/// Track process identity because a new launch can reuse an old terminal ID.
pub struct Snapshot<Process> {
    captured: Option<HashMap<i32, Weak<Process>>>,
    transferred: bool,
}

impl<Process> Default for Snapshot<Process> {
    fn default() -> Self {
        Self {
            captured: None,
            transferred: false,
        }
    }
}

impl<Process> Snapshot<Process> {
    pub fn transferred(&self) -> bool {
        self.transferred
    }

    pub fn begin(&mut self, empty: bool) {
        self.captured = empty.then(HashMap::new);
    }

    pub fn invalidate(&mut self) {
        self.captured = None;
    }

    pub fn record(&mut self, captured: HashMap<i32, Weak<Process>>) {
        self.captured = Some(captured);
    }

    pub fn can_commit<'a>(
        &self,
        mut live: impl ExactSizeIterator<Item = (i32, &'a Arc<Process>)>,
    ) -> bool
    where
        Process: 'a,
    {
        !self.transferred
            && self.captured.as_ref().is_some_and(|captured| {
                captured.len() == live.len()
                    && live.all(|(id, process)| {
                        captured
                            .get(&id)
                            .is_some_and(|saved| saved.as_ptr() == Arc::as_ptr(process))
                    })
            })
    }

    pub fn commit(&mut self) {
        self.transferred = true;
    }

    pub fn can_capture(&self, total: usize, limit: usize) -> bool {
        !self.transferred && total <= limit
    }

    pub fn can_restore(
        &self,
        existing: usize,
        limit: usize,
        mut ids: impl ExactSizeIterator<Item = i32>,
        mut in_use: impl FnMut(i32) -> bool,
    ) -> bool {
        let mut unique = HashSet::new();
        self.can_capture(existing + ids.len(), limit)
            && ids.all(|id| (1_000..100_000).contains(&id) && !in_use(id) && unique.insert(id))
    }
}
