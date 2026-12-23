//! [ag] Track the executable behind a permanent macOS installation path.

use super::install;
use super::monitor;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;

pub(super) fn active(root: &Path) -> bool {
    root.ends_with("packages/agoodkind")
        && root
            .join("current")
            .symlink_metadata()
            .is_ok_and(|info| info.is_dir())
}

pub(super) fn is_current(root: &Path, cli: &Path) -> bool {
    cli == root.join("current/bin/codex") && active(root)
}

pub(super) fn version(cli: &Path) -> Result<(semver::Version, u64)> {
    let release = install::executable_version(cli)?;
    install::fork_version(&release).context("Invalid installed fork version")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    pub(super) fn from_metadata(info: &fs::Metadata) -> Self {
        Self {
            device: info.dev(),
            inode: info.ino(),
            size: info.len(),
            modified: (info.mtime(), info.mtime_nsec()),
            changed: (info.ctime(), info.ctime_nsec()),
        }
    }

    pub(crate) fn read(path: &Path) -> Result<Self> {
        Ok(Self::from_metadata(&fs::metadata(path)?))
    }

    pub(crate) fn check(self, path: &Path) -> Result<()> {
        ensure!(
            Self::read(path)? == self,
            "The installed CLI changed during verification"
        );
        Ok(())
    }
}

fn verify_previous(cli: &Path, expected: &str) -> Result<()> {
    ensure!(cli.canonicalize()? == cli, "The previous CLI path changed");
    let stamp = Stamp::read(cli)?;
    monitor::verify_package(cli, expected, install::verify)?;
    stamp.check(cli)
}

/// A terminal may have postponed its restart across more than one release.
/// Check the actual backup before using it and leave a working daemon alone.
pub(crate) fn reopen_path(
    candidate: &Path,
    running: &str,
    attempted: Option<(&str, Stamp)>,
    rejected_config: impl FnOnce() -> bool,
) -> Result<Option<(String, PathBuf)>> {
    let root = super::location()?.canonicalize()?;
    if !is_current(&root, candidate) {
        return Ok(None);
    }
    let selected = install::executable_version(candidate)?;
    if selected == running {
        // Another terminal has already restored this version.
        verify_previous(candidate, running)?;
        return Ok(Some((selected, candidate.to_owned())));
    }
    let (failed, stamp) = attempted.context("The launcher did not verify this CLI")?;
    ensure!(
        selected == failed,
        "Another terminal changed the selected release"
    );
    stamp.check(candidate)?;
    let previous = install::stable::previous(&root)?;
    let release = install::executable_version(&previous)?;
    ensure!(
        version(&previous)? < version(candidate)?,
        "Invalid previous CLI release"
    );
    verify_previous(&previous, &release)?;
    if !rejected_config() {
        stamp.check(candidate)?;
        match install::stable::rollback(&root, failed) {
            Ok(()) => {
                verify_previous(candidate, &release)?;
                return Ok(Some((release, candidate.to_owned())));
            }
            Err(error) => {
                tracing::warn!(%error, "Cannot restore the shared installation. Reopening this terminal with its backup.");
            }
        }
    }
    stamp.check(candidate)?;
    ensure!(
        install::stable::previous(&root)? == previous,
        "The backup changed during recovery"
    );
    verify_previous(&previous, &release)?;
    Ok(Some((release, previous)))
}
