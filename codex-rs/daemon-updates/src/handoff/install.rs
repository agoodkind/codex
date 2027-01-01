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

#[derive(Debug, PartialEq, Eq)]
pub enum Installer<'a> {
    Upstream,
    Stop,
    Fork(&'a str),
}

pub fn installer(release: &str, scheduled: bool) -> Result<Installer<'_>> {
    select(release, scheduled, APPLE_SILICON, FORK_TARGET)
}

fn select<'a>(
    release: &'a str,
    scheduled: bool,
    apple_silicon: bool,
    target: &str,
) -> Result<Installer<'a>> {
    let version = release
        .strip_suffix(target)
        .and_then(|name| name.strip_suffix('-'));
    if !apple_silicon && (target.is_empty() || version.and_then(fork_version).is_none()) {
        return Ok(Installer::Upstream);
    }
    let version = version.context("The daemon package does not match the current platform")?;
    // Only an explicit update can switch an official installation to the fork.
    if scheduled && release_version(version).is_some_and(|(_, revision)| revision == 0) {
        return Ok(Installer::Stop);
    }
    Ok(Installer::Fork(version))
}

pub fn download_source(scheduled: bool, current: &Path, target: &str) -> Option<Source> {
    if scheduled {
        return Some(Source::Scheduled);
    }
    supports_pair(current, target).then_some(Source::Manual)
}

pub struct Package {
    pub stable: bool,
    pub automatic: bool,
}

impl Package {
    pub fn classify(version: &str, target: &str, missing: bool) -> Self {
        let stable = release_version(version).is_some_and(|(version, revision)| {
            (FORK_UPDATES || revision == 0)
                && (version.major, version.minor, version.patch) != (0, 0, 0)
        });
        Self {
            stable,
            automatic: stable
                && (APPLE_SILICON
                    || missing
                    || (fork_version(version).is_some() && target == FORK_TARGET)),
        }
    }
}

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
