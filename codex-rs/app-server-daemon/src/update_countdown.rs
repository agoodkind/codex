//! [ag] Coordinate a managed update across the local server and its terminals.

use crate::fork_release::open_lock_file;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;
use uuid::Uuid;

/// Show the final 10 seconds of the shared update countdown.
pub const COUNTDOWN_DURATION: Duration = Duration::from_secs(10);
const POSTPONEMENT: Duration = Duration::from_secs(15 * 60);
const STATE: &str = "update-countdown.json";
const OWNER: &str = "update-countdown-owner.lock";
const EDITOR: &str = "update-countdown.lock";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCountdown {
    pub id: Uuid,
    pub version: String,
    pub restart_cli: bool,
    pub phase: UpdatePhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum UpdatePhase {
    Countdown { deadline_ms: u64 },
    Updating,
    Finished { installed: bool },
}

/// Report the current update or its last recorded result. A live lease
/// distinguishes a pending update from a record left by an exited updater.
pub fn status(home: &Path) -> Result<Option<UpdateCountdown>> {
    let directory = home.join(crate::STATE_DIR_NAME);
    let Some(state) = read_state(&directory)? else {
        return Ok(None);
    };
    if matches!(state.phase, UpdatePhase::Finished { .. }) {
        return Ok(Some(state));
    }
    // Read again after a concurrent postponement finishes writing its deadline.
    let _edit = lock_state(&directory)?;
    let current = read_state(&directory)?;
    if owner_active(&directory)? {
        return Ok(current);
    }
    Ok(current.filter(|state| matches!(state.phase, UpdatePhase::Finished { .. })))
}

/// Postpone the specified update if its countdown has not expired.
pub fn postpone(home: &Path, id: Uuid) -> Result<bool> {
    postpone_with_clock(&home.join(crate::STATE_DIR_NAME), id, timestamp)
}

fn postpone_with_clock(directory: &Path, id: Uuid, clock: impl FnOnce() -> u64) -> Result<bool> {
    let _edit = lock_state(directory)?;
    if !owner_active(directory)? {
        return Ok(false);
    }
    let Some(mut state) = read_state(directory)? else {
        return Ok(false);
    };
    let UpdatePhase::Countdown { deadline_ms } = state.phase else {
        return Ok(false);
    };
    let now = clock();
    if state.id != id || now >= deadline_ms {
        return Ok(false);
    }
    state.phase = UpdatePhase::Countdown {
        deadline_ms: now.saturating_add(millis(POSTPONEMENT)),
    };
    write_state(directory, &state)?;
    Ok(true)
}

pub(crate) struct Countdown {
    directory: PathBuf,
    state: UpdateCountdown,
    _owner: fs::File,
}

impl Countdown {
    pub(crate) fn start(directory: &Path, root: &Path, release: &str) -> Result<Self> {
        let suffix = format!("-{}", crate::FORK_TARGET);
        let version = release
            .strip_suffix(&suffix)
            .map(|version| version.strip_prefix('v').unwrap_or(version))
            .context("The daemon update release has an invalid platform")?;
        codex_build_info::release_version(version)
            .context("The daemon update release has an invalid version")?;
        #[cfg(target_os = "macos")]
        let restart_cli = crate::fork_release::stable::shares_cli_package(root, release);
        #[cfg(not(target_os = "macos"))]
        let restart_cli = {
            let _ = root;
            false
        };
        Self::start_at(directory, version.to_owned(), restart_cli, timestamp())
    }

    fn start_at(directory: &Path, version: String, restart_cli: bool, now: u64) -> Result<Self> {
        let _edit = lock_state(directory)?;
        let owner = open_lock_file(&directory.join(OWNER))?;
        owner
            .try_lock()
            .context("Another daemon update already has a countdown")?;
        let state = UpdateCountdown {
            id: Uuid::new_v4(),
            version,
            restart_cli,
            phase: UpdatePhase::Countdown {
                deadline_ms: now.saturating_add(millis(COUNTDOWN_DURATION)),
            },
        };
        write_state(directory, &state)?;
        Ok(Self {
            directory: directory.to_path_buf(),
            state,
            _owner: owner,
        })
    }

    pub(crate) async fn wait(&mut self) -> Result<()> {
        while let Some(remaining) = self.commit_or_wait(timestamp())? {
            tokio::time::sleep(remaining).await;
        }
        Ok(())
    }

    fn commit_or_wait(&mut self, now: u64) -> Result<Option<Duration>> {
        let _edit = lock_state(&self.directory)?;
        let state =
            read_state(&self.directory)?.context("The daemon update countdown is missing")?;
        ensure!(
            state.id == self.state.id,
            "The daemon update countdown changed"
        );
        let UpdatePhase::Countdown { deadline_ms } = state.phase else {
            anyhow::bail!("The daemon update countdown already ended");
        };
        if now < deadline_ms {
            return Ok(Some(Duration::from_millis(deadline_ms - now)));
        }
        self.state.phase = UpdatePhase::Updating;
        write_state(&self.directory, &self.state)?;
        Ok(None)
    }

    pub(crate) fn finish(mut self, installed: bool) {
        self.state.phase = UpdatePhase::Finished { installed };
    }
}

impl Drop for Countdown {
    fn drop(&mut self) {
        if !matches!(self.state.phase, UpdatePhase::Finished { .. }) {
            self.state.phase = UpdatePhase::Finished { installed: false };
        }
        if let Err(error) = self.write_result() {
            tracing::warn!(%error, "Cannot record the daemon update result");
        }
    }
}

impl Countdown {
    fn write_result(&self) -> Result<()> {
        let _edit = lock_state(&self.directory)?;
        write_state(&self.directory, &self.state)
    }
}

fn owner_active(directory: &Path) -> Result<bool> {
    match open_lock_file(&directory.join(OWNER))?.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

fn lock_state(directory: &Path) -> Result<fs::File> {
    let file = open_lock_file(&directory.join(EDITOR))?;
    file.lock()?;
    Ok(file)
}

fn read_state(directory: &Path) -> Result<Option<UpdateCountdown>> {
    match fs::read(directory.join(STATE)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_state(directory: &Path, state: &UpdateCountdown) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer(temp.as_file_mut(), state)?;
    temp.persist(directory.join(STATE))?;
    Ok(())
}

fn millis(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn timestamp() -> u64 {
    millis(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests;
