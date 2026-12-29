//! [ag] Match server receipts to restored inputs before the queue can submit them.

use super::super::ChatWidget;
use super::MessageDelivery;
use super::QueuedInputAction;
use super::UserMessageSource;
use crate::app_server_session::LocalUpdateReceipts;
use crate::chatwidget::user_messages::UpdateRetry;

impl MessageDelivery {
    pub(in crate::chatwidget) fn from_retry(retry: Option<UpdateRetry>) -> Self {
        retry.map(Self::VerifiedMissing).unwrap_or(Self::Unsent)
    }
}

impl ChatWidget {
    pub(in crate::chatwidget) fn mark_update_receipts(&mut self) {
        let queue = &mut self.input_queue;
        if self
            .remote_connection
            .as_ref()
            .is_some_and(|server| server.is_local_daemon)
        {
            for message in &mut queue.queued_user_messages {
                if matches!(&message.delivery, MessageDelivery::Unconfirmed(id) if id.as_ref().is_none_or(String::is_empty))
                {
                    message.delivery = MessageDelivery::ReviewRequired(None);
                }
            }
        }
        queue.fork.recovery_ids = queue
            .queued_user_messages
            .iter()
            .filter_map(|message| match &message.delivery {
                MessageDelivery::Unconfirmed(Some(id))
                | MessageDelivery::HeldSteer { client_id: id, .. }
                | MessageDelivery::RetrySteer {
                    client_id: id,
                    ready: false,
                    ..
                } if !id.is_empty() && !id.starts_with("offline-") => Some(id.clone()),
                _ => None,
            })
            .collect();
    }

    pub(in crate::chatwidget) fn can_retry_update_steer(&self) -> bool {
        self.pending_image_submission.is_none()
            && !self.input_queue.user_turn_pending_start
            && self.input_queue.rejected_steers_queue.is_empty()
            && !self.review.is_review_mode
            && !self.server_retiring()
            && self.input_queue.queued_user_messages.front().is_some_and(|row| {
                matches!(&row.delivery, MessageDelivery::VerifiedMissing(retry)
                    if retry.continuation.is_some() && self.handoff_turn_id() == retry.continuation.as_deref())
            })
    }

    pub(in crate::chatwidget) fn show_update_review_notice(&mut self) {
        self.add_info_message(
            "Codex could not verify delivery. Press Esc to edit the last message or Up to review the queue.".to_string(),
            /*hint*/ None,
        );
    }

    pub(in crate::chatwidget) fn queue_needs_review(&self) -> bool {
        self.input_queue
            .queued_user_messages
            .iter()
            .any(|message| matches!(message.delivery, MessageDelivery::ReviewRequired(_)))
    }

    pub(crate) fn local_update_pending(&self) -> Vec<(String, Option<String>)> {
        let queue = &self.input_queue;
        if queue.fork.recovery_ids.is_empty() || !queue.awaiting_dispatch.is_empty() {
            return Vec::new();
        }
        self.input_queue
            .queued_user_messages
            .iter()
            .filter(|message| {
                message.is_unconfirmed()
                    && !matches!(message.delivery, MessageDelivery::AwaitingDispatch(_))
            })
            .filter_map(|message| {
                let id = message.unconfirmed_user_message_id()?;
                queue
                    .fork
                    .recovery_ids
                    .contains(id)
                    .then(|| (id.to_owned(), message.steer_turn_id().map(str::to_owned)))
            })
            .collect()
    }

    pub(crate) fn apply_local_update_receipts(&mut self, receipts: LocalUpdateReceipts) {
        let queue = &mut self.input_queue;
        let confirmed = receipts
            .confirmed
            .into_iter()
            .filter(|id| queue.fork.recovery_ids.remove(id))
            .collect::<Vec<_>>();
        self.reconcile_recovered_messages(&confirmed);
        let queue = &mut self.input_queue;
        for message in &mut queue.queued_user_messages {
            if !message.is_unconfirmed()
                || matches!(
                    message.source,
                    UserMessageSource::QuestionAnswer | UserMessageSource::SafetyRecourse
                )
            {
                continue;
            }
            if let Some(id) = message.unconfirmed_user_message_id()
                && message.legacy_steer_turn.is_none()
                && receipts.missing.contains(id)
                && queue.fork.recovery_ids.remove(id)
            {
                // The original submission already resolved shell and slash commands.
                message.delivery = MessageDelivery::VerifiedMissing(UpdateRetry {
                    client_id: id.to_owned(),
                    continuation: receipts.continuations.get(id).cloned(),
                });
                message.action = QueuedInputAction::Literal;
            } else if !receipts.retry_later
                && let Some(id) = message.unconfirmed_user_message_id()
                && queue.fork.recovery_ids.contains(id)
            {
                message.delivery = MessageDelivery::ReviewRequired(Some(id.to_owned()));
            }
        }
        if self.queue_needs_review() {
            self.show_update_review_notice();
        }
        self.refresh_pending_input_preview();
        self.request_redraw();
        self.maybe_send_next_queued_input();
    }
}
