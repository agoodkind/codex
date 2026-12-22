//! [ag] Finds persisted prompts that belong to one conversation.

use std::fs::OpenOptions;
use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;

use memchr::memmem;

use super::HISTORY_READ_BUFFER_SIZE;
use super::HistoryConfig;
use super::HistoryEntry;
use super::MAX_RETRIES;
use super::RETRY_SLEEP;
use super::history_filepath;
use super::log_identity;

/// Returns every record of `conversation_id` with its absolute offset, from oldest to newest.
///
/// The scan skips malformed rows. This function blocks while it waits for a shared file lock.
/// Callers on an async runtime should wrap it in `spawn_blocking`.
///
/// # Errors
///
/// Returns an I/O error when the history file cannot be opened, inspected, locked, or read, or
/// when it is no longer the file identified by `log_id`.
pub fn lookup_thread_entries(
    log_id: u64,
    conversation_id: impl std::fmt::Display,
    config: &HistoryConfig,
) -> std::io::Result<Vec<(usize, HistoryEntry)>> {
    let file = OpenOptions::new()
        .read(true)
        .open(history_filepath(config))?;
    let current_log_id = log_identity(&file.metadata()?).unwrap_or(0);
    if log_id != 0 && current_log_id != log_id {
        return Err(std::io::Error::other("message history file was replaced"));
    }

    let conversation_id = conversation_id.to_string();
    for _ in 0..MAX_RETRIES {
        match file.try_lock_shared() {
            Ok(()) => return scan(&file, &conversation_id),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(RETRY_SLEEP),
            Err(error) => return Err(error.into()),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::WouldBlock,
        "could not acquire shared history lock after multiple attempts",
    ))
}

fn scan(file: impl Read, conversation_id: &str) -> std::io::Result<Vec<(usize, HistoryEntry)>> {
    let mut reader = BufReader::with_capacity(HISTORY_READ_BUFFER_SIZE, file);
    let finder = memmem::Finder::new(conversation_id);
    let mut entries = Vec::new();
    let mut line = Vec::new();
    for offset in 0.. {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        // Most rows belong to other conversations. Parse only rows that contain the ID.
        if finder.find(&line).is_some()
            && let Ok(entry) = serde_json::from_slice::<HistoryEntry>(&line)
            && entry.session_id == conversation_id
        {
            entries.push((offset, entry));
        }
    }
    Ok(entries)
}
