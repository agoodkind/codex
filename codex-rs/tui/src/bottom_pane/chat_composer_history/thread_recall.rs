//! [ag] Limits Up/Down recall to prompts from the current conversation.

use super::ChatComposerHistory;
use super::HistoryEntry;
use super::HistoryEntryResponse;
use super::HistorySearchDirection;
use crate::app_event::AppEvent;
use crate::app_event_sender::AppEventSender;
use codex_protocol::ThreadId;

impl ChatComposerHistory {
    /// Selects the nearest entry of this conversation at or beyond `offset`.
    ///
    /// If navigation needs persistent entries before they load, this function requests all of them
    /// and returns `None`. The cursor moves only when an entry exists, so Up preserves the oldest
    /// prompt.
    pub(super) fn recall_from(
        &mut self,
        offset: usize,
        direction: HistorySearchDirection,
        app_event_tx: &AppEventSender,
    ) -> Option<HistoryEntry> {
        let mut selected = Some(offset);
        if offset < self.persistent_entry_count {
            let Some(entries) = &self.thread_entries else {
                let request_in_flight = self.pending_recall.replace(direction).is_some();
                if !request_in_flight
                    && let (Some(thread_id), Some(log_id)) =
                        (self.thread_id, self.persistent_log_id)
                {
                    app_event_tx.send(AppEvent::LookupThreadMessageHistory { thread_id, log_id });
                }
                return None;
            };
            let is_new = |(_, entry): &(&usize, &HistoryEntry)| {
                !self.persistent_entry_duplicates_local(entry)
            };
            selected = match direction {
                HistorySearchDirection::Older => entries
                    .range(..=offset)
                    .rev()
                    .find(is_new)
                    .map(|(offset, _)| *offset),
                HistorySearchDirection::Newer => entries
                    .range(offset..)
                    .find(is_new)
                    .map(|(offset, _)| *offset)
                    .or(Some(self.persistent_entry_count)),
            };
        }

        self.pending_recall = None;
        let offset = selected?;
        let entry = match offset.checked_sub(self.persistent_entry_count) {
            Some(index) => self.local_history.get(index),
            None => self.thread_entries.as_ref()?.get(&offset),
        }?
        .clone();
        self.history_cursor = Some(offset as isize);
        self.record_recalled_text(entry.text.clone());
        Some(entry)
    }

    /// Stores this conversation's persistent entries and resumes the navigation that needs them.
    ///
    /// `entries` is `None` when the lookup failed. The next Up or Down requests them again.
    pub(crate) fn on_thread_entries_response(
        &mut self,
        thread_id: ThreadId,
        log_id: u64,
        entries: Option<Vec<(usize, String)>>,
        app_event_tx: &AppEventSender,
    ) -> HistoryEntryResponse {
        if !codex_message_history::recall::current_thread(
            self.thread_id,
            thread_id,
            self.persistent_log_id,
            log_id,
        ) {
            return HistoryEntryResponse::Ignored;
        }
        let direction = self.pending_recall.take();
        let Some(entries) = entries else {
            return HistoryEntryResponse::Ignored;
        };
        self.thread_entries = Some(
            entries
                .into_iter()
                // Local history already contains rows appended after the initial count.
                .filter(|(offset, _)| *offset < self.persistent_entry_count)
                .map(|(offset, text)| {
                    let entry =
                        HistoryEntry::new_with_at_mentions(text, self.at_mention_restore_enabled);
                    (offset, entry)
                })
                .collect(),
        );
        match direction {
            Some(HistorySearchDirection::Older) => self.navigate_up(app_event_tx),
            Some(HistorySearchDirection::Newer) => self.navigate_down(app_event_tx),
            None => None,
        }
        .map_or(HistoryEntryResponse::Ignored, HistoryEntryResponse::Found)
    }
}
