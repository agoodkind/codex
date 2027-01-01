use super::*;

const SIDE_STARTING_CONTEXT_LABEL: &str = "Side starting...";

impl ChatWidget {
    pub(super) fn start_compaction(&mut self, keep_percent: Option<u8>) {
        if self.blocks_direct_input {
            self.add_error_message(PARENT_OWNED_INPUT_MESSAGE.to_string());
            return;
        }
        self.clear_token_usage();
        if !self.bottom_pane.is_task_running() {
            self.bottom_pane.set_task_running(/*running*/ true);
        }
        self.bottom_pane.ensure_status_indicator();
        self.set_status(
            compaction::COMPACTION_HEADER.to_string(),
            Some(compaction::COMPACTION_DETAILS.to_string()),
            StatusDetailsCapitalization::Preserve,
            STATUS_DETAILS_DEFAULT_MAX_LINES,
        );
        self.input_queue.user_turn_pending_start = true;
        self.app_event_tx.compact(keep_percent);
    }

    pub(super) fn request_side_conversation(
        &mut self,
        parent_thread_id: ThreadId,
        user_message: Option<UserMessage>,
    ) {
        self.set_side_conversation_context_label(Some(SIDE_STARTING_CONTEXT_LABEL.to_string()));
        self.request_redraw();
        self.app_event_tx.send(AppEvent::StartSide {
            parent_thread_id,
            mode: if user_message.is_some() {
                crate::app_event::SideStartMode::New
            } else {
                crate::app_event::SideStartMode::Reuse
            },
            user_message,
        });
    }

    pub(super) fn request_model_command(&mut self) {
        let mode = self.active_mode_kind();
        if mode.is_delegation() {
            self.request_pair_action(codex_settings::subagent::Action::List(Some(mode)));
        } else {
            self.open_model_popup();
            self.defer_input_until_settings_applied();
        }
    }
}
