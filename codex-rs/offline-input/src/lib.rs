//! [ag] Each terminal must own the chat's pending input before it can restore or dispatch it.

use codex_protocol::ThreadId;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::Digest;
use sha2::Sha256;
use std::fs::File;
use std::fs::OpenOptions;
use std::io;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

pub struct Store<T> {
    lock: File,
    path: PathBuf,
    saved: Option<T>,
}

impl<T> Drop for Store<T> {
    fn drop(&mut self) {
        // A child process can still have a duplicate descriptor when the chat closes.
        if let Err(error) = self.lock.unlock() {
            tracing::warn!(%error, "Could not unlock the offline queue");
        }
    }
}

pub fn path(home: &Path, user: &str, workspace: &str, thread: ThreadId) -> PathBuf {
    let mut hash = Sha256::new();
    for part in [user, workspace] {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }
    home.join("offline-input")
        .join(format!("{:x}", hash.finalize()))
        .join(format!("{thread}.json"))
}

fn acquire(path: &Path) -> io::Result<File> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing input directory"))?;
    std::fs::create_dir_all(parent)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => io::Error::new(io::ErrorKind::WouldBlock,
            "Another terminal owns this chat's offline queue. Reopen the chat after that terminal closes.",
        ),
        std::fs::TryLockError::Error(error) => error,
    })?;
    Ok(lock)
}

impl<T: DeserializeOwned + Serialize> Store<T> {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let lock = acquire(&path)?;
        let saved = match File::open(&path) {
            Ok(file) => Some(serde_json::from_reader(io::BufReader::new(file))?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self { lock, path, saved })
    }

    pub fn input(&self) -> Option<&T> {
        self.saved.as_ref()
    }

    pub fn save(&mut self, input: T) -> io::Result<()> {
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("Missing input directory"))?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        let mut writer = io::BufWriter::new(temp.as_file_mut());
        serde_json::to_writer(&mut writer, &input)?;
        writer.flush()?;
        drop(writer);
        temp.persist(&self.path)?;
        self.saved = Some(input);
        Ok(())
    }

    pub fn clear(&mut self) -> io::Result<()> {
        if self.saved.is_some() {
            std::fs::remove_file(&self.path)?;
            self.saved = None;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests;

pub fn can_restore(queue_empty: bool, draft_empty: bool, saved_queue_present: bool) -> bool {
    queue_empty && (draft_empty || saved_queue_present)
}

pub struct SaveState {
    pub preparing_images: bool,
    pub submitting: bool,
    pub configured: bool,
}

impl SaveState {
    pub fn ready(&self) -> bool {
        !self.preparing_images && !self.submitting && self.configured
    }
}

pub fn should_write(ready: bool, store_open: bool, became_ready: bool) -> bool {
    !ready || store_open || became_ready
}

#[derive(Debug, PartialEq, Eq)]
pub enum Persistence {
    Unchanged,
    Clear,
    Save,
}

#[derive(Default)]
pub struct Contents {
    pub queued: bool,
    pub text: bool,
    pub local_images: bool,
    pub remote_images: bool,
    pub pending_pastes: bool,
}

impl Contents {
    pub fn persistence(&self, dirty: bool, same_draft: bool) -> Persistence {
        if !dirty && same_draft {
            return Persistence::Unchanged;
        }
        if self.queued
            || self.text
            || self.local_images
            || self.remote_images
            || self.pending_pastes
        {
            Persistence::Save
        } else {
            Persistence::Clear
        }
    }
}
