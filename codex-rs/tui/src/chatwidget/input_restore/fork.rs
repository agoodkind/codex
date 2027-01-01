//! [ag] Restore private editor state while preserving delivery receipts.

use super::*;
use crate::bottom_pane::ComposerDraft;
use crate::bottom_pane::QuestionState;
use crate::bottom_pane::RestartForm;
use codex_input_dispatch::recovery;
use codex_input_dispatch::recovery::Receipt;

impl ChatWidget {
    pub(super) fn finish_steer_interrupt(
        &mut self,
        reason: &TurnAbortReason,
        turn_id: Option<&str>,
    ) -> bool {
        if !self.sending_interrupt_steers()
            || *reason != TurnAbortReason::Interrupted
            || self.thread_stream_disconnected
        {
            return false;
        }
        self.clear_interrupt_input();
        if self.input_queue.pending_steers.is_empty() {
            // The model read the last steer before the interruption. Leave Tab input alone.
            self.show_interrupt(reason.clone(), turn_id, Some("Interrupted."));
            self.refresh_pending_input_preview();
        } else {
            self.show_interrupt(
                reason.clone(),
                turn_id,
                Some("Model interrupted to submit steer instructions."),
            );
            self.recover_interrupted_input(true);
        }
        true
    }

    pub(crate) fn stashed_draft(&self) -> Option<ComposerDraft> {
        self.bottom_pane.stashed_draft()
    }

    pub(crate) fn restore_stashed_draft(&mut self, draft: ComposerDraft) {
        self.bottom_pane.set_stashed_draft(Some(draft));
    }

    pub(in crate::chatwidget) fn update_forms(&self) -> Vec<RestartForm> {
        let mut forms = self.bottom_pane.restart_forms();
        if let Some(selected) = self
            .bottom_pane
            .selected_index_for_active_view(PLAN_VIEW_ID)
        {
            forms.push(RestartForm::Plan {
                turn: self.last_turn_id().map(str::to_owned),
                markdown: self.transcript.latest_proposed_plan_markdown.clone(),
                // Preserve the saved positions for clear context and stay in Plan.
                selected: match selected {
                    1 => 3,
                    2 => 1,
                    3 => 2,
                    index => index,
                },
            });
        }
        forms
    }

    pub(in crate::chatwidget) fn restore_update_forms(&mut self, forms: Vec<RestartForm>) {
        let mut requests = Vec::new();
        for form in forms {
            let RestartForm::Plan {
                turn,
                markdown,
                selected,
            } = form
            else {
                requests.push(form);
                continue;
            };
            // A completed decision must never reopen over a later turn.
            let form = codex_reconnect_policy::PlanForm {
                plan_mode: self.active_mode_kind() == ModeKind::Plan,
                busy: self.is_user_turn_pending_or_running(),
                followups: self.has_queued_follow_up_messages(),
                read_only: self.is_read_only_view(),
                active_view: self.bottom_pane.has_active_view(),
                current_turn: self.last_turn_id(),
                current_markdown: self.transcript.latest_proposed_plan_markdown.as_deref(),
            };
            if !form.can_restore(turn.as_deref(), markdown.as_deref()) {
                continue;
            }
            let mut params = plan_implementation::selection_view_params(
                collaboration_modes::default_mode_mask(self.model_catalog.as_ref()),
                markdown.as_deref(),
                self.plan_implementation_context_usage_label().as_deref(),
            );
            params.initial_selected_idx = Some(match selected {
                1 => 2,
                2 => 3,
                3 => 1,
                index => index,
            });
            self.bottom_pane.show_selection_view(params);
        }
        if !requests.is_empty() {
            self.bottom_pane.restore_restart_forms(requests);
        }
    }

    pub(super) fn restore_editor_forms(
        &mut self,
        forms: Vec<RestartForm>,
        questions: Option<QuestionState>,
    ) {
        if !forms.is_empty() {
            self.restore_update_forms(forms);
        }
        self.bottom_pane.restore_questions(questions);
    }

    pub(super) fn restore_delivery(
        &self,
        client_id: String,
        turn: Option<String>,
    ) -> MessageDelivery {
        match recovery::restore(
            client_id,
            turn,
            self.thread_params_mode == crate::ThreadParamsMode::Cloud,
        ) {
            Receipt::HeldSteer { client_id, turn_id } => {
                MessageDelivery::HeldSteer { client_id, turn_id }
            }
            Receipt::Unconfirmed(id) => MessageDelivery::Unconfirmed(Some(id)),
        }
    }

    pub(super) fn restore_update_receipts(&mut self, reconnect_pending: bool) {
        // [ag] Only attachment recovery can release an unconfirmed message.
        self.input_queue.fork.recovery_ids.clear();
        if reconnect_pending && self.thread_params_mode == crate::ThreadParamsMode::Embedded {
            self.mark_update_receipts();
        }
    }
}
