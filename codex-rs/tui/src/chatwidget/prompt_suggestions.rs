// [ag] The chat widget checks when to request a follow-up.
//! A returning chat can display its original request while generation continues.

use super::*;
use crate::prompt_suggestions::SuggestionRequest;
use codex_prompt_suggestions::TurnPhase;
use tokio_util::sync::CancellationToken;

impl ChatWidget {
    pub(crate) fn background_model_available(&self) -> bool {
        !self.workspace_pending() && !self.has_provider_error()
    }

    pub(crate) fn take_stash_refresh(&mut self) -> bool {
        self.bottom_pane.take_stash_refresh()
    }

    pub(crate) fn has_prompt_suggestion(&self) -> bool {
        self.bottom_pane.has_prompt_suggestion()
    }

    pub(crate) fn clear_prompt_suggestion(&mut self) {
        self.bottom_pane.clear_prompt_suggestion();
        self.turn_lifecycle.fork.suggestion_requested = false;
    }

    pub(crate) fn detach_prompt_suggestion(&mut self) {
        self.bottom_pane.detach_prompt_suggestion();
        self.turn_lifecycle.fork.suggestion_requested = false;
    }

    pub(crate) fn attach_prompt_suggestion(&mut self, request: SuggestionRequest) {
        self.turn_lifecycle.fork.suggestion_requested = true;
        self.bottom_pane.set_prompt_suggestion(request);
    }

    pub(crate) fn has_inherited_prompt_context(&self) -> bool {
        self.side_conversation_active() || self.forked_from.is_some()
    }

    // [ag] Both live and restored turns use their terminal status, even without loaded items.
    pub(crate) fn reconcile_prompt_suggestion(
        &mut self,
        turn_id: Option<String>,
        status: Option<TurnStatus>,
        pending: Option<SuggestionRequest>,
    ) {
        let refresh = self.bottom_pane.stash_refresh_pending();
        let eligibility = codex_prompt_suggestions::Eligibility {
            inherited: self.has_inherited_prompt_context(),
            workspace_pending: self.workspace_pending(),
            requested: self.turn_lifecycle.fork.suggestion_requested && !refresh,
            has_suggestion: self.has_prompt_suggestion(),
            enabled: self.local_settings.tui.prompt_suggestions_enabled(),
            composer_enabled: self.bottom_pane.composer_input_enabled(),
            busy: self.is_user_turn_pending_or_running(),
            read_only: self.is_read_only_view(),
            blocks_direct_input: self.blocks_direct_input,
            queued: self.has_queued_follow_up_messages(),
        };
        let phase = status.map(|status| match status {
            TurnStatus::Completed | TurnStatus::Failed => TurnPhase::Finished,
            TurnStatus::Interrupted => TurnPhase::Interrupted,
            TurnStatus::InProgress => TurnPhase::Running,
        });
        if !eligibility.can_suggest(turn_id.as_deref(), phase) {
            return;
        }
        if let Some(request) = pending.filter(|_| !refresh) {
            self.attach_prompt_suggestion(request);
        } else {
            self.request_prompt_suggestion(turn_id, /*manual*/ false, None);
        }
    }

    pub(crate) fn request_manual_suggestion(&mut self, guidance: Option<&str>) {
        self.request_prompt_suggestion(
            self.last_turn_id().map(str::to_owned),
            /*manual*/ true,
            guidance,
        );
    }

    fn request_prompt_suggestion(
        &mut self,
        turn_id: Option<String>,
        manual: bool,
        guidance: Option<&str>,
    ) {
        let Some(thread_id) = self.thread_id() else {
            if manual {
                self.add_error_message(
                    "Wait for the chat to connect before running /suggest.".into(),
                );
            }
            return;
        };
        let summary = self
            .turn_lifecycle
            .fork
            .suggestion_summary
            .or(self.config.model_reasoning_summary);
        let cancellation = CancellationToken::new();
        let request = SuggestionRequest {
            keys: if manual {
                Default::default()
            } else {
                crate::prompt_suggestions::resolve_keys(
                    self.local_settings.tui.suggestions.accept_key,
                    cancellation.clone(),
                )
            },
            manual,
            guidance: guidance.map(str::to_owned),
            empty_history: manual && turn_id.is_none() && !self.has_inherited_prompt_context(),
            thread_id,
            turn_id,
            summary,
            id: uuid::Uuid::new_v4(),
            generating: Default::default(),
            cancellation,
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
            && (request.manual || self.local_settings.tui.prompt_suggestions_enabled())
        {
            if request.manual && text.is_none() && !request.cancellation.is_cancelled() {
                self.add_error_message(
                    "Codex could not generate a draft. Try /suggest again.".into(),
                );
            }
            self.bottom_pane.apply_prompt_suggestion(request, text);
        }
    }
}

#[cfg(test)]
#[path = "prompt_suggestions_tests.rs"]
mod tests;
