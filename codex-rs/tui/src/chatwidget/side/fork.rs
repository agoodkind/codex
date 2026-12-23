//! [ag] Records whether a side chat is saved or temporary.

use super::*;
use crate::app_server_session::SideChatStorage;

impl ChatWidget {
    pub(crate) fn set_side_storage(&mut self, storage: Option<SideChatStorage>) {
        self.fork.side_storage = storage;
        self.set_side_conversation_active(storage.is_some());
    }

    /// A temporary side chat can inherit a persistent parent's configuration.
    pub(in crate::chatwidget) fn queues_locally(&self) -> bool {
        match self.fork.side_storage {
            Some(storage) => storage == SideChatStorage::Temporary,
            None => self.config.ephemeral,
        }
    }
}
