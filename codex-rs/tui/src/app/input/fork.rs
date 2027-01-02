//! [ag] A resumed chat can receive input before the widget shows the running turn.

use super::*;

impl App {
    pub(in crate::app) fn handle_update_input(&mut self, event: &TuiEvent) -> bool {
        if self.overlay.is_some() || !self.chat_widget.update_card_visible() {
            return false;
        }
        match event {
            TuiEvent::Paste(_) => true,
            TuiEvent::Key(key) => {
                if crate::key_hint::ctrl(KeyCode::Char('r')).is_press(*key)
                    && self.can_retry_reconnect()
                {
                    self.retry_reconnect();
                    return true;
                }
                !matches!(key.code, KeyCode::PageUp | KeyCode::PageDown)
                    && !crate::key_hint::ctrl(KeyCode::Char('c')).is_press(*key)
                    && !crate::text_selection::is_copy_key(*key)
            }
            _ => false,
        }
    }

    pub(super) async fn handle_empty_queue_key(
        &mut self,
        tui: &mut tui::Tui,
        key: KeyEvent,
        activation_key: Option<crate::key_hint::KeyBinding>,
    ) -> bool {
        if !self.chat_widget.queue_submission_key(key) {
            return false;
        }
        self.reset_backtrack_state();
        if key.code != KeyCode::Esc
            && !self.chat_widget.is_user_turn_pending_or_running()
            && let Some(thread_id) = self.chat_widget.thread_id()
            && let Some(turn_id) = self.active_turn_id_for_thread(thread_id).await
        {
            self.chat_widget.note_active_queue_turn(turn_id);
        }
        let action = self
            .chat_widget
            .handle_key_event_with_activation_key(key, activation_key);
        self.handle_widget_key_action(tui, action);
        true
    }
}
