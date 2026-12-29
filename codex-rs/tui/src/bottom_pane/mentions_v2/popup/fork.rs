//! [ag] Keep the connection warning outside the list of selectable mentions.

use super::Popup;
use crate::bottom_pane::mentions_v2::candidate::MentionType;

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
    pub(crate) fn set_chat_unavailable(&mut self, unavailable: bool) {
        self.chat_unavailable = unavailable;
    }

    pub(super) fn search_status(&self) -> SearchStatus {
        if self.chat_unavailable && self.search_mode.accepts(MentionType::Task) {
            SearchStatus::ChatsUnavailable
        } else {
            SearchStatus::Normal(self.file_search.empty_message())
        }
    }
}

#[cfg(test)]
mod tests;
