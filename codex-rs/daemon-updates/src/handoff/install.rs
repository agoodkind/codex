//! [ag] Choose the release channel and the action that the operator must confirm.

use super::Source;
use super::supports_pair;
use crate::APPLE_SILICON;
use crate::FORK_TARGET;
use crate::FORK_UPDATES;
use anyhow::Context;
use anyhow::Result;
use codex_build_info::fork_version;
use codex_build_info::release_version;
use std::path::Path;

#[cfg(test)]
mod tests;

mod channel; // [ag]
pub use channel::Installer;
pub use channel::Package;
pub use channel::download_source;
pub use channel::installer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DaemonInstallAction {
    Stopped,
    VerifyCurrent,
    Handoff,
    Restart,
}

pub struct Installation<'a> {
    pub running: bool,
    pub replacing: bool,
    pub automatic: bool,
    pub same_root: bool,
    pub previous: Option<&'a Path>,
}

impl Installation<'_> {
    /// The daemon checks the installation again under lock before replacing the package.
    pub fn action(
        &self,
        name: &str,
        standalone: impl FnOnce() -> Result<bool>,
    ) -> Result<DaemonInstallAction> {
        if !self.running {
            return Ok(DaemonInstallAction::Stopped);
        }
        if self.replacing
            && FORK_UPDATES
            && self.automatic
            && self.same_root
            && let Some(previous) = self.previous
            && supports_pair(previous, name)
            && standalone()?
        {
            if previous.file_name().and_then(|part| part.to_str()) == Some(name) {
                return Ok(DaemonInstallAction::VerifyCurrent);
            }
            return Ok(DaemonInstallAction::Handoff);
        }
        Ok(DaemonInstallAction::Restart)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SharedInstall {
    Manual,
    Scheduled,
    WaitForManual,
}

impl SharedInstall {
    pub fn request(manual: bool, automatic: bool) -> Self {
        match (manual, automatic) {
            (true, _) => Self::Manual,
            (false, true) => Self::Scheduled,
            (false, false) => Self::WaitForManual,
        }
    }

    pub fn requires_running_daemon_or_updater(self) -> bool {
        self != Self::WaitForManual
    }
}

pub fn revalidate_selection(
    expected: (&Path, &Path),
    current: (&Path, &Path),
    stable: impl FnOnce() -> Result<bool>,
) -> Result<()> {
    anyhow::ensure!(
        expected == current && stable()?,
        "The daemon package changed during the update"
    );
    Ok(())
}

pub fn revalidate_settings<T: Eq>(expected: &T, loaded: T) -> Result<()> {
    anyhow::ensure!(
        expected == &loaded,
        "Daemon settings changed during the handoff"
    );
    Ok(())
}

pub fn visible_replacement<'a>(
    visible: bool,
    selected: &str,
    original: &str,
    release: &'a str,
    platform: &str,
) -> Result<Option<&'a str>> {
    let suffix = format!("-{platform}");
    if !visible || original.strip_suffix(&suffix) != Some(selected) {
        return Ok(None);
    }
    let version = release
        .strip_suffix(&suffix)
        .context("Invalid daemon handoff target")?;
    release_version(version).context("Invalid daemon handoff version")?;
    Ok(Some(version))
}
