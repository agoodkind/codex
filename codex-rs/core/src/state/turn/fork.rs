//! [ag] Fork additions to `turn`.

use super::*;

impl TurnState {
    // [ag] A replacement cannot answer prompts or consume unsaved input.
    pub(crate) fn can_suspend_command(&self, call: &str, turn: &str) -> bool {
        let pending = self
            .pending_approvals
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.pending_input.is_empty()
            && self.pending_elicitations.is_empty()
            && self.pending_dynamic_tools.is_empty()
            && pending.len() == 1
            && pending.get(call).is_some_and(|entry| {
                entry.approval.turn_id == turn
                    && entry.approval.kind == codex_protocol::approvals::ExecApprovalKind::Command
                    && !entry.approval.sender.is_closed()
            })
    }

    pub(crate) fn can_suspend_for_update(&self) -> bool {
        self.pending_input.is_empty()
            && self.pending_elicitations.is_empty()
            && self.pending_dynamic_tools.is_empty()
            && self
                .pending_approvals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_empty()
    }
}
