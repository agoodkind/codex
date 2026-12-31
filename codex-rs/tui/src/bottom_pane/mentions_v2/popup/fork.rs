//! [ag] Keep the connection warning outside the list of selectable mentions.

use super::Popup;
use crate::bottom_pane::mentions_v2::candidate::MentionType;
use crate::bottom_pane::mentions_v2::search_mode::SearchMode;
use crate::task_mentions::ChatSearchStatus;

pub(in crate::bottom_pane::mentions_v2) enum SearchStatus {
    Normal(&'static str),
    ChatsUnavailable,
}

impl SearchStatus {
    pub(in crate::bottom_pane::mentions_v2) fn empty_message(&self) -> &'static str {
        match self {
            Self::Normal(message) => message,
            Self::ChatsUnavailable => "Chat mentions unavailable",
        }
    }
}

impl Popup {
    pub(crate) fn set_chat_search_status(&mut self, status: ChatSearchStatus) {
        self.chat_status = Some(status);
    }

    pub(super) fn restart_chat_search(&mut self) {
        if self.chat_status.is_some() {
            self.chat_status = Some(ChatSearchStatus::Searching);
        }
    }

    pub(super) fn search_status(&self) -> SearchStatus {
        match self.chat_status {
            Some(ChatSearchStatus::Unavailable) if self.search_mode.accepts(MentionType::Task) => {
                SearchStatus::ChatsUnavailable
            }
            Some(ChatSearchStatus::Searching) if self.search_mode == SearchMode::Chats => {
                SearchStatus::Normal("Searching…")
            }
            Some(ChatSearchStatus::Complete) if self.search_mode == SearchMode::Chats => {
                SearchStatus::Normal("No matches")
            }
            _ => SearchStatus::Normal(self.file_search.empty_message()),
        }
    }
}

#[cfg(test)]
mod tests;
