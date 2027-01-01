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

pub fn allows_snapshot(
    enabled: bool,
    cwd_matches_selection: bool,
    broker_enabled: bool,
    command: &[String],
) -> bool {
    enabled
        && (cwd_matches_selection || broker_enabled)
        && command.len() >= 3
        && (command[1] == "-lc" || (broker_enabled && command[1] == "-c"))
}

pub fn snapshot_matches(
    shell_policy_matches: bool,
    broker_enabled: bool,
    broker_matches: impl FnOnce() -> bool,
) -> bool {
    shell_policy_matches && (!broker_enabled || broker_matches())
}

pub fn replace_shell_metadata(
    exports: &mut HashMap<String, String>,
    key: &str,
    value: Option<String>,
    case_insensitive: bool,
) {
    if case_insensitive {
        exports.retain(|existing, _| !existing.eq_ignore_ascii_case(key));
    } else {
        exports.remove(key);
    }
    if let Some(value) = value {
        exports.insert(key.to_string(), value);
    }
}
