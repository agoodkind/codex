//! [ag] Decide which inputs can return to the composer or start a turn early.

use super::Action;
use super::Backend;
use super::Source;

#[cfg(test)]
mod tests;

pub fn can_drain(backend: &dyn Backend, connecting: bool, focused: bool) -> bool {
    !connecting && focused && super::can_run_queued(backend)
}

pub fn can_withdraw(source: Source, cloud: bool, needs_confirmation: bool, rendered: bool) -> bool {
    !cloud && !needs_confirmation && !rendered && source != Source::QuestionAnswer
}

pub fn awaits_receipt(review_required: bool, unconfirmed: bool, awaiting_attachment: bool) -> bool {
    !review_required && (unconfirmed || awaiting_attachment)
}

#[derive(Default)]
pub struct Waiting {
    pub draft: bool,
    pub preparing_images: bool,
    pub queued: usize,
    pub pending_steers: bool,
    pub rejected_steers: bool,
}

pub struct SteerRequest {
    pub running_or_admitted: bool,
    pub recovered_answers: bool,
    pub reviewing: bool,
    pub interrupt_pending: bool,
    pub first_can_combine: bool,
}

#[derive(Default)]
pub struct SendRequest {
    pub steer: bool,
    pub workspace_pending: bool,
    pub running: bool,
    pub interrupt_pending: bool,
    pub cloud: bool,
    pub unconfirmed: bool,
    pub needs_review: bool,
    pub reviewing: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Send {
    QueueDraft,
    SubmitDraft,
    WaitForInterrupt,
    Cloud,
    ReviewDelivery,
    WaitForReceipt,
    WaitForSteer,
    Drain,
    CancelReviewFirst,
    Steer,
    InterruptSteers,
    Interrupt,
}

impl Waiting {
    /// Image preparation and steers held for reconnect use separate recovery paths.
    pub fn can_edit_follow_up(&self, last_held_steer: bool) -> bool {
        !self.preparing_images && (self.queued > 0 || self.rejected_steers) && !last_held_steer
    }

    pub fn can_take_back<'a>(
        &self,
        has_withdrawable_steers: impl FnOnce() -> bool,
        messages: impl IntoIterator<Item = (Action<'a>, bool)>,
    ) -> bool {
        self.preparing_images
            || self.rejected_steers
            || has_withdrawable_steers()
            || messages
                .into_iter()
                .any(|(action, awaiting_receipt)| self.can_recall(action, awaiting_receipt))
    }

    pub fn can_steer(&self, request: SteerRequest) -> bool {
        request.running_or_admitted
            && !request.recovered_answers
            && !request.reviewing
            && !self.preparing_images
            && !self.rejected_steers
            && !request.interrupt_pending
            && request.first_can_combine
    }

    /// A shell command must occupy the composer by itself.
    pub fn can_recall(&self, action: Action<'_>, awaiting_receipt: bool) -> bool {
        !awaiting_receipt
            && (!action.is_shell()
                || (!self.draft
                    && !self.preparing_images
                    && !self.pending_steers
                    && !self.rejected_steers
                    && self.queued == 1))
    }

    pub fn restore_slash_as_text(&self) -> bool {
        self.queued > 1 || self.rejected_steers || self.draft
    }

    pub fn send_now(&self, request: SendRequest) -> Send {
        if request.workspace_pending {
            return Send::QueueDraft;
        }
        if !request.running && (self.draft || (self.queued == 0 && !self.rejected_steers)) {
            return Send::SubmitDraft;
        }
        if request.interrupt_pending {
            return Send::WaitForInterrupt;
        }
        if request.cloud {
            return Send::Cloud;
        }
        if request.unconfirmed {
            return if request.needs_review {
                Send::ReviewDelivery
            } else {
                Send::WaitForReceipt
            };
        }
        if request.running && request.steer {
            if !self.pending_steers {
                return Send::Steer;
            }
            if request.reviewing {
                return Send::CancelReviewFirst;
            }
            return Send::InterruptSteers;
        }
        if !request.running {
            return if self.pending_steers {
                Send::WaitForSteer
            } else {
                Send::Drain
            };
        }
        if request.reviewing && (self.pending_steers || self.rejected_steers) {
            return Send::CancelReviewFirst;
        }
        Send::Interrupt
    }
}

pub struct ReceiptLookup {
    pub local: bool,
    pub offline: bool,
    pub selected_backend: bool,
    pub read_only: bool,
    pub daemon_updating: bool,
    pub server_retiring: bool,
}

impl ReceiptLookup {
    pub fn allowed(self) -> bool {
        self.local
            && !self.offline
            && self.selected_backend
            && !self.read_only
            && !self.daemon_updating
            && !self.server_retiring
    }
}

pub enum StashAction {
    Nothing,
    Stash,
    Restore,
    KeepBoth,
}

pub fn stash_action(empty: bool, has_stash: bool) -> StashAction {
    match (empty, has_stash) {
        (true, false) => StashAction::Nothing,
        (true, true) => StashAction::Restore,
        (false, false) => StashAction::Stash,
        (false, true) => StashAction::KeepBoth,
    }
}

pub fn combine_prefix<Message>(
    messages: impl Iterator<Item = Message>,
    can_combine: impl Fn(&Message) -> bool,
    include_pending: bool,
    pending_answers: bool,
    rejected_steers: bool,
) -> Option<usize> {
    if (include_pending && pending_answers) || rejected_steers {
        return None;
    }
    Some(messages.take_while(can_combine).count())
}

pub fn partition_records<Message, History>(
    messages: impl IntoIterator<Item = Message>,
    mut history: impl Iterator<Item = History>,
    default_history: impl Fn() -> History,
    select: impl Fn(&Message) -> bool,
) -> (Vec<(Message, History)>, Vec<(Message, History)>) {
    messages
        .into_iter()
        .map(|message| (message, history.next().unwrap_or_else(&default_history)))
        .partition(|(message, _)| select(message))
}

pub fn prepend_records<Message, History>(
    messages: &mut std::collections::VecDeque<Message>,
    history: &mut std::collections::VecDeque<History>,
    records: impl DoubleEndedIterator<Item = (Message, History)>,
) {
    for (message, record) in records.rev() {
        messages.push_front(message);
        history.push_front(record);
    }
}
