//! [ag] Identify the update source and check whether both releases support handoff.

use crate::FORK_TARGET;
use codex_build_info::release_version;
use std::path::Path;

pub mod diagnostics; // [ag]
pub mod install;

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
