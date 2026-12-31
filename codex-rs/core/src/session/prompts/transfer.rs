//! [ag] Keep both kinds of prompt open while the new daemon registers the pending reply.

use super::ReplyTo;
use crate::session::turn_suspension::question;
use crate::state::ActiveTurn;

impl<T> ReplyTo<T> {
    pub(super) fn with_transfer(mut self, active: &ActiveTurn) -> Self {
        if let Some(task) = active.running() {
            self.transferred = Some(question::transferred(&task.turn_context));
        }
        self
    }
}
