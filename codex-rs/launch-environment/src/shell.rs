//! [ag] Select the shell exports and snapshot for a turn.

use std::collections::HashMap;

#[cfg(test)]
mod tests;

pub enum ExecutorExports {
    Complete,
    Overlay,
}

impl ExecutorExports {
    /// Remote executors inherit their own exports, even when a terminal manages local exports.
    pub fn select(managed: bool, remote: bool) -> Self {
        if managed && !remote {
            Self::Complete
        } else {
            Self::Overlay
        }
    }

    pub fn overlay_base(self, exports: HashMap<String, String>) -> Option<HashMap<String, String>> {
        match self {
            Self::Complete => None,
            Self::Overlay => Some(exports),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotSource<S> {
    Prewarmed,
    Capture { revision: u64, sandbox: Option<S> },
}

impl<S> SnapshotSource<S> {
    /// A credential broker requires a sandbox even when a prewarmed snapshot exists.
    pub fn select(revision: u64, broker_enabled: bool, sandbox: Option<S>) -> Option<Self> {
        if broker_enabled {
            return Some(Self::Capture {
                revision,
                sandbox: Some(sandbox?),
            });
        }
        if revision == 0 {
            return Some(Self::Prewarmed);
        }
        Some(Self::Capture {
            revision,
            sandbox: None,
        })
    }
}
