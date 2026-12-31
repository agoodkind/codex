//! [ag] Restore private editor state while preserving delivery receipts.

use super::*;
use crate::bottom_pane::ComposerDraft;
use crate::bottom_pane::QuestionState;
use crate::bottom_pane::RestartForm;
use codex_input_dispatch::recovery;
use codex_input_dispatch::recovery::Receipt;

impl ChatWidget {
    pub(crate) fn stashed_draft(&self) -> Option<ComposerDraft> {
        self.bottom_pane.stashed_draft()
    }

    pub(crate) fn restore_stashed_draft(&mut self, draft: ComposerDraft) {
        self.bottom_pane.set_stashed_draft(Some(draft));
    }

    pub(super) fn restore_editor_forms(
        &mut self,
        forms: Vec<RestartForm>,
        questions: Option<QuestionState>,
    ) {
        if !forms.is_empty() {
            self.bottom_pane.restore_restart_forms(forms);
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
