//! [ag] Install the CLI and managed server at one permanent macOS path.
//! The daemon keeps the previous package for handoff verification and recovery.

use super::executable_version;
use super::fork_version;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;

const BIN: &str = "bin/codex";

fn swap(left: &Path, right: &Path) -> Result<()> {
    let from = CString::new(left.as_os_str().as_bytes())?;
    let to = CString::new(right.as_os_str().as_bytes())?;
    // SAFETY: Both strings remain valid for the entire system call.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error()).with_context(|| {
            format!("Cannot exchange {} and {}", left.display(), right.display())
        });
    }
    Ok(())
}

fn link_tree(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir(destination)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            link_tree(&path, &target)?;
        } else if kind.is_file() {
            fs::hard_link(&path, &target)?;
        } else {
            ensure!(
                entry.file_name() == "codex" && fs::read_link(&path)? == Path::new(BIN),
                "Unexpected link in the Codex package at {}",
                path.display()
            );
        }
    }
    Ok(())
}

fn same_file(left: &Path, right: &Path) -> Result<bool> {
    let left = left.symlink_metadata()?;
    let right = right.symlink_metadata()?;
    Ok(left.is_file() && right.is_file() && left.dev() == right.dev() && left.ino() == right.ino())
}

fn present(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn activate(root: &Path, package: &Path) -> Result<()> {
    let current = root.join("current");
    let backup = root.join("previous");
    let stage = tempfile::tempdir_in(root)?;
    let candidate = stage.path().join("candidate");
    link_tree(package, &candidate)?;
    if !present(&current)? {
        fs::rename(candidate, current)?;
        return Ok(());
    }
    if current.is_symlink() {
        // Materialize the old package before the first upgrade. Its relative
        // link would point elsewhere if we moved it into the staging folder.
        let legacy = current.canonicalize()?;
        let base = root.canonicalize()?;
        let folder = legacy
            .strip_prefix(&base)
            .context("CLI selection outside the package directory")?;
        ensure!(
            matches!(folder.components().count(), 1 | 2) && legacy.join(BIN).is_file(),
            "Unexpected CLI selection"
        );
        let old = stage.path().join("legacy");
        link_tree(&legacy, &old)?;
        swap(&old, &current)?;
    }
    ensure!(
        current.is_dir() && current.join(BIN).is_file(),
        "Invalid current Codex package"
    );
    if same_file(&current.join(BIN), &candidate.join(BIN))? {
        return Ok(());
    }
    if present(&backup)? {
        ensure!(
            backup.symlink_metadata()?.is_dir() && backup.join(BIN).is_file(),
            "Invalid previous Codex package"
        );
        swap(&candidate, &backup)?;
    } else {
        fs::rename(&candidate, &backup)?;
    }
    // The old executable and all its resources stay available together.
    swap(&backup, &current)
}

pub fn previous(root: &Path) -> Result<PathBuf> {
    let path = root.join("previous").join(BIN);
    ensure!(
        path.is_file() && path.canonicalize()? == path,
        "Missing previous Codex package"
    );
    Ok(path)
}

pub fn rollback(root: &Path, failed_version: &str) -> Result<()> {
    let daemon = root.with_file_name("app-server-daemon");
    let _claim = daemon
        .is_dir()
        .then(|| crate::update_loop::fork::claim_update(&daemon))
        .transpose()?;
    let current = root.join("current");
    let bin = current.join(BIN);
    ensure!(
        executable_version(&bin)? == failed_version,
        "Another update replaced the failed release"
    );
    let managed = daemon.join("current").join(BIN);
    ensure!(
        !managed.is_file() || managed.canonicalize()? != bin,
        "The managed server already uses this release"
    );
    let prior = previous(root)?;
    let version = executable_version(&prior)?;
    ensure!(
        fork_version(&version).context("Invalid previous version")?
            < fork_version(failed_version).context("Invalid failed version")?,
        "Invalid rollback version"
    );
    super::verify_package(&root.join("previous"), &version)?;
    super::verify(super::Check::Signature(
        &prior,
        super::Signer::for_path(Path::new(BIN))?,
    ))?;
    let marker = tempfile::NamedTempFile::new_in(root)?;
    fs::write(marker.path(), format!("v{failed_version}"))?;
    marker.persist(root.join("failed-restart-version"))?;
    swap(&current, &root.join("previous"))
}

// The caller may already run inside another async runtime.
fn on_worker<T: Send, F: Future<Output = Result<T>>>(task: impl FnOnce() -> F + Send) -> Result<T> {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(task())
            })
            .join()
            .map_err(|_| anyhow::anyhow!("The Codex update worker exited unexpectedly"))?
    })
}

/// Ask the managed updater to install a release. Return false if the caller must install it.
pub fn request_update(root: &Path, version: &str, manual: bool) -> Result<bool> {
    if !root.ends_with("packages/agoodkind") {
        return Ok(false);
    }
    on_worker(|| crate::update_loop::fork::request_release(root, version, manual))
}

pub(super) fn install(root: &Path, stage: &Path, version: &str, manual: bool) -> Result<()> {
    let daemon = root.with_file_name("app-server-daemon");
    fs::create_dir_all(&daemon)?;
    let _claim = crate::update_loop::fork::claim_update(&daemon)?;
    let current = root.join("current").join(BIN);
    if current.is_file() {
        let installed = executable_version(&current)?;
        ensure!(
            fork_version(&installed).context("Invalid installed CLI version")?
                <= fork_version(version).context("Invalid update version")?,
            "A newer CLI is already installed"
        );
    }
    let managed = daemon.join("current").join(BIN);
    if managed.is_file() && executable_version(&managed).is_ok_and(|v| fork_version(&v).is_some()) {
        return on_worker(|| {
            crate::update_loop::fork::install_shared(&daemon, stage, version, manual)
        });
    }
    activate(root, &stage.join("payload"))
}

fn cli_root(daemon: &Path) -> Option<PathBuf> {
    daemon
        .ends_with("packages/app-server-daemon")
        .then(|| daemon.with_file_name("agoodkind"))
}

pub(crate) fn publish(daemon: &Path, release: &Path) -> Result<()> {
    let Some(root) = cli_root(daemon) else {
        return Ok(());
    };
    let Some(version) = release
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(release_version)
        .and_then(fork_version)
    else {
        return Ok(());
    };
    if !root.is_dir() {
        fs::create_dir_all(&root)?;
    }
    let current = root.join("current").join(BIN);
    if current.is_file() {
        let installed = executable_version(&current)?;
        ensure!(
            fork_version(&installed).is_some_and(|v| v <= version),
            "A newer or unsupported CLI is already installed"
        );
    }
    select(daemon, &root, release)
}

pub(crate) fn shares_cli_package(daemon: &Path, release: &str) -> bool {
    cli_root(daemon).is_some() && release_version(release).and_then(fork_version).is_some()
}

fn release_version(release: &str) -> Option<&str> {
    release
        .strip_suffix(crate::FORK_TARGET)
        .and_then(|name| name.strip_suffix('-'))
}

// macOS can report either name of a hard-linked executable. Only the installed
// package has a regular executable. The active daemon release links to it.
fn select(daemon: &Path, root: &Path, release: &Path) -> Result<()> {
    let bin = root.join("current").join(BIN);
    let target = release.join(BIN);
    if points_to_current(release) {
        return Ok(());
    }
    let prior = daemon.join("current");
    let stage = tempfile::tempdir_in(daemon)?;
    let alias = stage.path().join("alias");
    std::os::unix::fs::symlink(&bin, &alias)?;
    let shared = prior.is_symlink() && points_to_current(&prior.canonicalize()?);
    if shared {
        // Pin the outgoing file before exchanging the directories. The handoff
        // still checks this file against the original process's recorded digest.
        fs::hard_link(&bin, stage.path().join("retired"))?;
        fs::rename(stage.path().join("retired"), prior.join(BIN))?;
    }
    if let Err(error) = activate(root, release) {
        if shared {
            fs::rename(alias, prior.join(BIN))?;
        }
        return Err(error);
    }
    if let Err(error) = fs::rename(&alias, &target) {
        undo(root)?;
        if shared {
            fs::rename(alias, prior.join(BIN))?;
        }
        return Err(error.into());
    }
    Ok(())
}

fn undo(root: &Path) -> Result<()> {
    let current = root.join("current");
    let backup = root.join("previous");
    if backup.join(BIN).is_file() {
        swap(&current, &backup)?;
    } else {
        fs::rename(current, backup)?;
    }
    Ok(())
}

pub(crate) fn restore(daemon: &Path, failed: &Path, previous: &Path) -> Result<()> {
    let Some(root) = cli_root(daemon) else {
        return Ok(());
    };
    if !points_to_current(failed) {
        return Ok(());
    }
    let bin = root.join("current").join(BIN);
    let stage = tempfile::tempdir_in(daemon)?;
    let alias = stage.path().join("alias");
    fs::hard_link(&bin, &alias)?;
    swap(&alias, &failed.join(BIN))?;
    undo(&root)?;
    if bin.is_file() && previous.join(BIN).is_file() && same_file(&bin, &previous.join(BIN))? {
        fs::rename(alias, previous.join(BIN))?;
    }
    Ok(())
}

pub(crate) fn points_to_current(release: &Path) -> bool {
    let Some(root) = release.ancestors().nth(2).and_then(cli_root) else {
        return false;
    };
    let bin = root.join("current").join(BIN);
    release
        .parent()
        .is_some_and(|dir| dir.ends_with("releases"))
        && fs::read_link(release.join(BIN)).is_ok_and(|link| link == bin)
        && bin.canonicalize().is_ok_and(|path| path == bin)
}

// A handoff moves the original executable to the backup. Accept that specific
// relocation only when the release still identifies the same backup file.
pub(crate) fn retired(
    release: &Path,
    original: &crate::managed_install::ExecutableIdentity,
) -> Result<bool> {
    let Some(root) = release.ancestors().nth(2).and_then(cli_root) else {
        return Ok(false);
    };
    Ok(original.path_digest
        == Some(crate::managed_install::path_digest(
            &root.join("current").join(BIN),
        ))
        && same_file(&release.join(BIN), &previous(&root)?)?)
}

#[cfg(test)]
mod tests;
