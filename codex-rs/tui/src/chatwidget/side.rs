//! Chat widget hooks for side-conversation mode.
//!
//! App-level side-thread lifecycle lives in `app::side`; this module owns the
//! chat-surface pieces that side mode toggles, such as the composer placeholder,
//! footer label, and inline `/side` message submission behavior.

use super::*;

impl ChatWidget {
    pub(crate) fn side_chat_creation_state(&self) -> crate::sidebar_chooser::NewChatState {
        if self.thread_id.is_some() && self.turn_lifecycle.has_turn_history {
            crate::sidebar_chooser::NewChatState::Available
        } else {
            crate::sidebar_chooser::NewChatState::WaitingForMainMessage
        }
    }

    pub(crate) fn submit_user_message_as_plain_user_turn(
        &mut self,
        user_message: UserMessage,
    ) -> Option<AppCommand> {
        self.submit_user_message_with_shell_escape_policy(user_message, ShellEscapePolicy::Disallow)
    }

    #[cfg(test)]
    pub(crate) fn set_side_conversation_active(&mut self, active: bool) {
        self.set_side_storage(
            active.then_some(crate::app_server_session::SideChatStorage::Attached),
        );
    }

    pub(crate) fn set_side_storage(
        &mut self,
        storage: Option<crate::app_server_session::SideChatStorage>,
    ) {
        self.side_storage = storage;
        let active = storage.is_some();
        let placeholder = if active {
            self.side_placeholder_text.clone()
        } else {
            self.normal_placeholder_text.clone()
        };
        self.bottom_pane.set_placeholder_text(placeholder);
        self.bottom_pane.set_side_conversation_active(active);
        if self.blocks_direct_input && !active {
            self.bottom_pane.set_parent_owned_thread();
        }
    }

    pub(crate) fn side_conversation_active(&self) -> bool {
        self.side_storage.is_some()
    }

    // [ag] A temporary side chat can inherit a persistent parent's configuration.
    pub(super) fn queues_locally(&self) -> bool {
        match self.side_storage {
            Some(storage) => storage == crate::app_server_session::SideChatStorage::Temporary,
            None => self.config.ephemeral,
        }
    }

    pub(crate) fn set_side_conversation_context_label(&mut self, label: Option<String>) {
        self.bottom_pane.set_side_conversation_context_label(label);
    }
}
