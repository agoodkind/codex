//! Removes stale snapshots before planned daemon replacements.

use std::io::ErrorKind;
use std::path::Path;

use anyhow::Context;
use anyhow::Result;

use crate::Daemon;

pub(crate) fn discard_pending(daemon: &Daemon) -> Result<()> {
    discard_snapshot(&daemon.recovery_file()?)
}

fn discard_snapshot(path: &Path) -> Result<()> {
    match clear_snapshot_for_replacement(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::InvalidData => {
            if !path.symlink_metadata()?.is_file() {
                return Err(error).context("Cannot archive unreadable daemon recovery data");
            }
            let parent = path.parent().context("Missing daemon recovery directory")?;
            let archive = tempfile::Builder::new()
                .prefix("unreadable-recovery-")
                .tempdir_in(parent)?;
            let file = archive.path().join("loaded-threads.json");
            std::fs::rename(path, &file)?;
            let _ = archive.keep();
            tracing::warn!(path = %file.display(), "Codex archived unreadable daemon recovery data.");
            Ok(())
        }
        Err(error) => Err(error).context("failed to clear daemon recovery file"),
    }
}

pub(crate) fn clear_snapshot_for_replacement(path: &Path) -> std::io::Result<()> {
    codex_app_server_transport::daemon_recovery::read_snapshot(path)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests;
