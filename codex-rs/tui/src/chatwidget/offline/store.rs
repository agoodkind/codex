//! Each terminal must own the chat's pending input before it can restore or dispatch it.

use super::RestartInput;
use super::WorkspaceCheck;
use crate::chatwidget::user_messages::MessageDelivery;
use codex_protocol::ThreadId;
use sha2::Digest;
use sha2::Sha256;
use std::fs::File;
use std::fs::OpenOptions;
use std::io;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

pub(super) struct Store {
    lock: File,
    path: PathBuf,
    saved: Option<RestartInput>,
}

impl Drop for Store {
    fn drop(&mut self) {
        // A child process can still have a duplicate descriptor when the chat closes.
        if let Err(error) = self.lock.unlock() {
            tracing::warn!(%error, "Could not unlock the offline queue");
        }
    }
}

pub(super) fn path(home: &Path, owner: &WorkspaceCheck, thread: ThreadId) -> PathBuf {
    let mut hash = Sha256::new();
    for part in [&owner.user, &owner.workspace] {
        hash.update(part.len().to_le_bytes());
        hash.update(part.as_bytes());
    }
    home.join("offline-input")
        .join(format!("{:x}", hash.finalize()))
        .join(format!("{thread}.json"))
}

impl Store {
    pub(super) fn open(path: PathBuf) -> io::Result<Self> {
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
        let saved = match File::open(&path) {
            Ok(file) => Some(serde_json::from_reader(io::BufReader::new(file))?),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        Ok(Self { lock, path, saved })
    }

    pub(super) fn input(&self) -> Option<RestartInput> {
        self.saved.clone()
    }

    pub(super) fn save(&mut self, input: RestartInput) -> io::Result<()> {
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

    pub(super) fn clear(&mut self) -> io::Result<()> {
        if self.saved.is_some() {
            std::fs::remove_file(&self.path)?;
            self.saved = None;
        }
        Ok(())
    }

    // Record the receipt before submitting. A restart must reconcile an uncertain send.
    pub(super) fn dispatch(&mut self, client_id: &str) -> io::Result<()> {
        let Some(mut input) = self.input() else {
            return Ok(());
        };
        if let Some(message) = input.state.queued_user_messages.front_mut()
            && message.delivery == MessageDelivery::Unsent
        {
            message.delivery = MessageDelivery::Unconfirmed(Some(client_id.to_owned()));
            self.save(input)?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "store_tests.rs"]
mod tests;
