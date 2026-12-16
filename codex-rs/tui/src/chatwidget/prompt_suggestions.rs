// [ag] The chat widget checks when to request a follow-up.
//! A returning chat can display its original request while generation continues.

use super::*;
use crate::prompt_suggestions::SuggestionRequest;
use tokio_util::sync::CancellationToken;

impl ChatWidget {
    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.bottom_pane.has_prompt_suggestion()
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        self.bottom_pane.clear_prompt_suggestion();
        self.turn_lifecycle.suggestion_requested = false;
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.bottom_pane.detach_prompt_suggestion();
        self.turn_lifecycle.suggestion_requested = false;
    }

    pub(crate) fn attach_prompt_suggestion(&mut self, request: SuggestionRequest) {
        self.turn_lifecycle.suggestion_requested = true;
        self.bottom_pane.set_prompt_suggestion(request);
    }

    fn has_inherited_prompt_context(&self) -> bool {
        self.side_conversation_active() || self.forked_from.is_some()
    }

    pub(crate) fn ready_for_prompt_suggestion(&mut self) -> bool {
        if self.has_prompt_suggestion() {
            return false;
        }
        if !self.composer_is_empty() || self.is_in_paste_burst() {
            self.turn_lifecycle.suggestion_requested = false;
            return false;
        }
        (self.turn_lifecycle.has_turn_history || self.has_inherited_prompt_context())
            && !self.turn_lifecycle.suggestion_requested
            && self.local_settings.tui.prompt_suggestions_enabled()
            && self.app_event_tx.view_focused()
            && self.bottom_pane.composer_input_enabled()
            && !self.is_user_turn_pending_or_running()
            && !self.is_read_only_view()
            && !self.blocks_direct_input
            && !self.has_queued_follow_up_messages()
    }

    pub(crate) fn suggest_next_prompt(&mut self, turn_id: Option<String>) {
        if !self.ready_for_prompt_suggestion()
            || (turn_id.is_none() && !self.has_inherited_prompt_context())
        {
            return;
        }
        let Some(thread_id) = self.thread_id() else {
            return;
        };
        let summary = self
            .turn_lifecycle
            .suggestion_summary
            .or(self.config.model_reasoning_summary);
        let cancellation = CancellationToken::new();
        let request = SuggestionRequest {
            keys: crate::prompt_suggestions::SuggestionKeys::resolve(
                self.local_settings.tui.prompt_suggestion_key,
                cancellation.clone(),
            ),
            thread_id,
            turn_id,
            summary,
            id: uuid::Uuid::new_v4(),
            generating: Default::default(),
            cancellation,
            generation_finished: CancellationToken::new(),
        };
        self.attach_prompt_suggestion(request.clone());
        self.app_event_tx
            .send(AppEvent::GeneratePromptSuggestion(request));
    }

    pub(crate) fn apply_prompt_suggestion(
        &mut self,
        request: &SuggestionRequest,
        text: Option<String>,
    ) {
        if self.thread_id() == Some(request.thread_id)
            && self.local_settings.tui.prompt_suggestions_enabled()
        {
            self.bottom_pane.apply_prompt_suggestion(request, text);
        }
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
