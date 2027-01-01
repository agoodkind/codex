//! [ag] Match history records and replies to the conversation that requested them.

use super::HistoryEntry;

impl HistoryEntry {
    pub(super) fn belongs_to(&self, conversation: &str) -> bool {
        self.session_id == conversation
    }
}

pub fn thread_entry_text(
    conversation: impl std::fmt::Display,
    entry: Option<HistoryEntry>,
) -> Option<String> {
    entry
        .filter(|entry| entry.belongs_to(&conversation.to_string()))
        .map(|entry| entry.text)
}

pub fn current_log(expected: Option<u64>, received: u64) -> bool {
    expected == Some(received)
}

pub fn current_thread<Id: PartialEq>(
    expected: Option<Id>,
    received: Id,
    expected_log: Option<u64>,
    log: u64,
) -> bool {
    expected == Some(received) && current_log(expected_log, log)
}

#[cfg(test)]
mod tests;
