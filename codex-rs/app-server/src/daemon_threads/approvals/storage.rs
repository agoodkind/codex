use std::fs;
use std::io;
use std::io::Write;
use std::path::Path;

use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;

use super::PendingChatToolApproval;

const STATE_FILE: &str = "daemon-pending-chat-approvals.json";
const LOCK_FILE: &str = "daemon-pending-chat-approvals.lock";

const fn current_version() -> u64 {
    1
}

#[derive(Deserialize, Serialize)]
pub(super) struct SavedPendingApprovals {
    #[serde(default = "current_version")]
    schema_version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    writer: Option<String>,
    pub(super) approvals: Vec<PendingChatToolApproval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) questions: Vec<(ThreadId, codex_core::UpdateQuestion)>,
}

fn lock(codex_home: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(codex_home.join(LOCK_FILE))?;
    file.try_lock()?;
    Ok(file)
}

fn pending_record(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(metadata) if metadata.is_file() => Ok(true),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Expected a regular pending chat approval file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn archive(path: &Path) -> io::Result<()> {
    let archived = path.with_extension(format!("archived-{}", uuid::Uuid::new_v4()));
    fs::rename(path, &archived)?;
    tracing::warn!(path = %archived.display(), "Codex archived pending chat approvals that it did not restore.");
    Ok(())
}

fn decode(path: &Path) -> io::Result<SavedPendingApprovals> {
    let saved: SavedPendingApprovals = serde_json::from_slice(&fs::read(path)?)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if saved.schema_version != current_version() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Unsupported pending chat approval version",
        ));
    }
    Ok(saved)
}

pub(super) fn consume(
    codex_home: &Path,
    expected_writer: Option<&str>,
) -> io::Result<Option<SavedPendingApprovals>> {
    let path = codex_home.join(STATE_FILE);
    if !pending_record(&path)? {
        return Ok(None);
    }
    let _lock = lock(codex_home)?;
    if !pending_record(&path)? {
        return Ok(None);
    }
    let saved = match decode(&path) {
        Ok(saved) => saved,
        Err(error) => {
            archive(&path)?;
            return Err(error);
        }
    };
    if saved.writer.as_deref() != expected_writer {
        archive(&path)?;
        return Ok(None);
    }
    fs::remove_file(&path)?;
    Ok(Some(saved))
}

pub(super) fn save(
    codex_home: &Path,
    writer: Option<String>,
    approvals: Vec<PendingChatToolApproval>,
    questions: Vec<(ThreadId, codex_core::UpdateQuestion)>,
) -> io::Result<()> {
    let path = codex_home.join(STATE_FILE);
    let empty = approvals.is_empty() && questions.is_empty();
    if empty && !pending_record(&path)? {
        return Ok(());
    }
    fs::create_dir_all(codex_home)?;
    let _lock = lock(codex_home)?;
    let file = if empty {
        None
    } else {
        let mut file = tempfile::NamedTempFile::new_in(codex_home)?;
        serde_json::to_writer(
            &mut file,
            &SavedPendingApprovals {
                schema_version: current_version(),
                writer,
                approvals,
                questions,
            },
        )?;
        file.flush()?;
        file.as_file().sync_all()?;
        Some(file)
    };
    if pending_record(&path)? {
        archive(&path)?;
    }
    if let Some(file) = file {
        file.persist(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
