//! [ag] Decide whether the active update can promote the new daemon or must roll back.

use crate::FORK_TARGET;
use codex_build_info::release_version;
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    Scheduled,
    Manual,
    Cli { existing: bool },
}

impl Source {
    pub fn enabled(self, auto_update_enabled: bool) -> bool {
        self != Self::Scheduled || auto_update_enabled
    }

    pub fn existing_package(self) -> bool {
        matches!(self, Self::Cli { existing: true })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Manual => "manual",
            Self::Cli { .. } => "from-cli",
        }
    }
}

// [ag] Version 0.177.4+ag.13 introduced the managed handoff protocol.
pub fn supports_handoff(release: &str) -> bool {
    release
        .strip_suffix(FORK_TARGET)
        .and_then(|name| name.strip_suffix('-'))
        .and_then(release_version)
        .is_some_and(|(upstream, revision)| {
            revision != 0 && (upstream, revision) >= (semver::Version::new(0, 177, 4), 13)
        })
}

pub fn supports_pair(previous: &Path, name: &str) -> bool {
    previous
        .file_name()
        .and_then(|release| release.to_str())
        .is_some_and(supports_handoff)
        && supports_handoff(name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Starting,
    Routing,
    Restarting,
    Promoted,
    Reverting,
    Reverted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    RetryForward,
    ResumePromotion,
    Rollback,
}

impl Phase {
    pub fn recovery(self, live: bool, canceled: bool, attempts: u64) -> Recovery {
        if !live || matches!(self, Self::Starting | Self::Reverting | Self::Reverted) {
            return Recovery::Rollback;
        }
        if !canceled && attempts < 2 {
            return Recovery::RetryForward;
        }
        match self {
            // A lost promotion reply does not authorize draining the new public server.
            Self::Promoted | Self::Restarting => Recovery::ResumePromotion,
            _ => Recovery::Rollback,
        }
    }
}
