use super::scan_index_from_end_by_id;
use super::session_index_path;
use codex_protocol::ThreadId;
use std::io;
use std::path::Path;

/// Look up the latest local title once when constructing a message cell.
pub fn message_thread_title(home: &Path, id: &ThreadId) -> io::Result<Option<String>> {
    match scan_index_from_end_by_id(&session_index_path(home), id) {
        Ok(entry) => Ok(entry.map(|e| e.thread_name)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
