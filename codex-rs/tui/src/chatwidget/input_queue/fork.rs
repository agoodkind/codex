//! [ag] Take back or send the messages that wait behind a running turn.
//!
//! Up moves every waiting message into the composer without stopping the turn. The server
//! already has the steers. It returns only those that the model has not read.
//! With an empty composer, Esc edits the latest follow-up and Enter sends waiting messages.
//! Send now combines messages up to the first queued command into one turn.

use super::super::user_messages::merge_user_messages_with_history_record;
use super::super::user_messages::remap_colliding_paste_placeholders;
use super::super::user_messages::user_message_for_restore;
use super::super::*;
use super::MessageDelivery;
use super::PendingSteer;
use super::QueuedInputAction;
use super::QueuedUserMessage;
use super::UserMessageHistoryRecord;
use super::UserMessageSource;
use codex_input_dispatch::queue_keys::QueueKeys;
use codex_input_dispatch::recovery;
use codex_input_dispatch::recovery::FollowUps;
use codex_input_dispatch::waiting;
use codex_input_dispatch::waiting::Send as SendAction;
use codex_input_dispatch::waiting::SendRequest;
use codex_input_dispatch::waiting::SteerRequest;
use codex_input_dispatch::waiting::Waiting;
use std::collections::HashSet;

const FLASH_DURATION: Duration = Duration::from_secs(3);

/// Fork state in the input queue.
#[derive(Clone, Debug, Default)]
pub(in crate::chatwidget) struct QueueForkState {
    send_after_interrupt: Option<InterruptInput>,
    /// Only recovered inputs can participate in automatic receipt checks.
    pub(in crate::chatwidget) recovery_ids: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InterruptInput {
    Draft,
    Steers,
    Queue,
}

fn awaits_receipt(message: &QueuedUserMessage) -> bool {
    waiting::awaits_receipt(
        matches!(message.delivery, MessageDelivery::ReviewRequired(_)),
        message.is_unconfirmed(),
        matches!(message.delivery, MessageDelivery::AwaitingAttachment(_)),
    )
}

/// Commands and answers must stay separate from ordinary messages.
fn can_combine(message: &QueuedUserMessage) -> bool {
    recovery::can_combine(
        message.source.into(),
        message.into(),
        message.delivery == MessageDelivery::Unsent,
        message.prepared_images.is_some(),
    )
}

impl ChatWidget {
    /// Remember the active turn before handling a shortcut in a resumed chat.
    pub(crate) fn note_active_queue_turn(&mut self, turn_id: String) {
        self.turn_lifecycle.admitted_turn_id = Some(turn_id);
        self.update_task_running_state();
    }

    fn queue_keys(&self) -> QueueKeys {
        QueueKeys {
            blocked: self.blocks_direct_input,
            in_room: self.dot_room.is_some(),
            disconnected: self.thread_stream_disconnected,
            overlay: self.shortcut_overlay_visible(),
            modal_or_popup: !self.bottom_pane.no_modal_or_popup_active(),
            cloud: self.thread_params_mode == crate::ThreadParamsMode::Cloud,
            waiting: self.has_queued_follow_up_messages()
                || !self.input_queue.pending_steers.is_empty(),
        }
    }

    pub(crate) fn queue_submission_key(&self, key: KeyEvent) -> bool {
        self.empty_queue_key(key)
            || self.queue_keys().submit_when_idle(
                self.is_user_turn_pending_or_running(),
                self.chat_keymap.send_queued_now.is_pressed(key)
                    || key_hint::plain(KeyCode::Enter).is_press(key),
            )
    }

    /// Reserve plain keys before transcript navigation can consume them.
    pub(crate) fn empty_queue_key(&self, key: KeyEvent) -> bool {
        if !matches!(key.code, KeyCode::Esc | KeyCode::Enter)
            || key.kind != KeyEventKind::Press
            || !key.modifiers.is_empty()
        {
            return false;
        }
        self.queue_keys().empty_composer(
            key.code == KeyCode::Esc,
            || self.composer_is_empty(),
            || {
                !self.should_handle_vim_insert_escape(key)
                    && !self.bottom_pane.has_manual_suggestion()
                    && self.can_edit_queued_follow_up()
            },
        )
    }

    fn can_edit_queued_follow_up(&self) -> bool {
        self.waiting_input().can_edit_follow_up(
            self.input_queue
                .queued_user_messages
                .back()
                .is_some_and(|row| row.steer_turn_id().is_some()),
        )
    }

    pub(in crate::chatwidget) fn handle_empty_queue_key(&mut self, key: KeyEvent) -> bool {
        if !self.empty_queue_key(key) {
            return false;
        }
        if key.code == KeyCode::Enter {
            self.send_waiting_input(/*steer*/ true);
        } else if self
            .input_queue
            .queued_user_messages
            .back()
            .is_some_and(awaits_receipt)
        {
            self.show_queue_notice(
                "Wait for Codex to confirm delivery before editing this message.",
            );
        } else if !self.block_recovered_recall()
            && let Some(composer) = self.pop_latest_queued_composer_state()
        {
            self.restore_composer_state(composer);
            self.refresh_startup_recovery();
            self.refresh_pending_input_preview();
            self.request_redraw();
        }
        true
    }

    /// Handle the keys that take back or send waiting messages.
    pub(in crate::chatwidget) fn handle_queue_key(&mut self, key: KeyEvent) -> bool {
        if key.kind != KeyEventKind::Press
            || self.blocks_direct_input
            || self.dot_room.is_some()
            || !self.bottom_pane.no_modal_or_popup_active()
        {
            return false;
        }
        if self.chat_keymap.send_queued_now.is_pressed(key) {
            self.send_waiting_input(/*steer*/ false);
            return true;
        }
        if self.has_messages_to_take_back() && self.bottom_pane.moves_above_first_line(key) {
            self.take_back_queued_messages();
            return true;
        }
        false
    }

    fn waiting_input(&self) -> Waiting {
        Waiting {
            draft: !self.composer_is_empty(),
            preparing_images: self.pending_image_submission.is_some(),
            queued: self.input_queue.queued_user_messages.len(),
            pending_steers: !self.input_queue.pending_steers.is_empty(),
            rejected_steers: !self.input_queue.rejected_steers_queue.is_empty(),
        }
    }

    fn has_messages_to_take_back(&self) -> bool {
        self.waiting_input().can_take_back(
            || self.withdrawable_steers().next().is_some(),
            self.input_queue
                .queued_user_messages
                .iter()
                .map(|message| (message.into(), awaits_receipt(message))),
        )
    }

    fn take_back_queued_messages(&mut self) {
        if self.block_recovered_recall() {
            return;
        }
        let waiting = self.waiting_input();
        self.requeue_image_submission();
        self.request_steer_withdrawal();

        // The server answers for the steers. Leave them in the list until then.
        let steers = std::mem::take(&mut self.input_queue.pending_steers);
        let kept = self.split_off_queued_messages(|message| {
            !waiting.can_recall(message.into(), awaits_receipt(message))
        });
        // Up restores the whole queue for editing. A leading command must not
        // interpret a separate message or the current draft as its arguments.
        if self.waiting_input().restore_slash_as_text() {
            for message in &mut self.input_queue.queued_user_messages {
                if message.action == QueuedInputAction::ParseSlash {
                    message.action = QueuedInputAction::Literal;
                }
            }
        }
        let restored = self.drain_pending_messages_for_restore();
        self.input_queue.pending_steers = steers;
        self.append_queued_messages(kept);

        if let Some(composer) = restored {
            self.restore_composer_state(composer);
            self.refresh_startup_recovery();
        }
        self.refresh_pending_input_preview();
        self.request_redraw();
    }

    fn withdrawable_steers(&self) -> impl Iterator<Item = &PendingSteer> {
        let cloud = self.thread_params_mode == crate::ThreadParamsMode::Cloud;
        self.input_queue.pending_steers.iter().filter(move |steer| {
            waiting::can_withdraw(
                steer.source.into(),
                cloud,
                steer.needs_confirmation,
                steer.optimistically_rendered,
            )
        })
    }

    /// Show each shortcut only while it works.
    pub(in crate::chatwidget) fn refresh_queue_hints(&mut self) {
        let connected = !self.thread_stream_disconnected;
        let cloud = self.thread_params_mode == crate::ThreadParamsMode::Cloud;
        let take_back = connected && self.has_messages_to_take_back();
        let edit_last = connected
            && self.can_edit_queued_follow_up()
            && !self
                .input_queue
                .queued_user_messages
                .back()
                .is_some_and(awaits_receipt);
        let send_now = connected
            && !cloud
            && !self.workspace_pending()
            && !self.input_queue.has_unconfirmed_messages()
            && !self.input_queue.submit_pending_steers_after_interrupt;
        let interrupt_steers = send_now
            && self.is_user_turn_pending_or_running()
            && !self.review.is_review_mode
            && !self.input_queue.pending_steers.is_empty();
        self.bottom_pane.set_queue_hints(
            take_back,
            send_now,
            edit_last,
            self.can_steer_queue() && !interrupt_steers,
            interrupt_steers,
        );
    }

    fn request_steer_withdrawal(&self) {
        let client_ids: Vec<_> = self
            .withdrawable_steers()
            .map(|steer| steer.client_id.clone())
            .collect();
        if !client_ids.is_empty()
            && let Some(thread_id) = self.thread_id()
            && let Some(turn_id) = self.last_turn_id()
        {
            self.app_event_tx.send(AppEvent::WithdrawSteers {
                thread_id,
                turn_id: turn_id.to_owned(),
                client_ids,
            });
        }
    }

    /// Restore the steers that the server removed, ahead of the current draft.
    pub(crate) fn finish_steer_withdrawal(
        &mut self,
        requested: &[String],
        result: color_eyre::Result<Vec<String>>,
    ) {
        let withdrawn = match result {
            Ok(withdrawn) => withdrawn,
            Err(error) => {
                tracing::warn!(%error, "failed to take back steers");
                self.show_queue_notice("This server cannot return messages sent with Enter.");
                return;
            }
        };
        let messages: Vec<_> = requested
            .iter()
            .filter(|id| withdrawn.contains(id))
            .filter_map(|id| self.input_queue.take_pending_steer(id))
            .map(|steer| user_message_for_restore(steer.user_message, &steer.history_record))
            .collect();
        if messages.len() < requested.len() {
            self.show_queue_notice("Codex already read some of these messages.");
        }
        if !messages.is_empty() {
            self.restore_user_message_to_composer(merge_user_messages(messages));
            self.refresh_startup_recovery();
        }
        self.refresh_pending_input_preview();
        self.request_redraw();
    }

    fn show_queue_notice(&mut self, text: &'static str) {
        self.bottom_pane
            .show_footer_flash(text.dim().into(), FLASH_DURATION);
        self.request_redraw();
    }

    fn send_waiting_input(&mut self, steer: bool) {
        let request = SendRequest {
            steer,
            workspace_pending: self.workspace_pending(),
            running: self.is_user_turn_pending_or_running(),
            interrupt_pending: self.input_queue.submit_pending_steers_after_interrupt,
            cloud: self.thread_params_mode == crate::ThreadParamsMode::Cloud,
            unconfirmed: self.input_queue.has_unconfirmed_messages(),
            needs_review: self.queue_needs_review(),
            reviewing: self.review.is_review_mode,
        };
        let action = self.waiting_input().send_now(request);
        match action {
            SendAction::QueueDraft => return self.submit_draft(true),
            SendAction::SubmitDraft => return self.submit_draft(false),
            SendAction::WaitForInterrupt => return,
            SendAction::Cloud => {
                return self.show_queue_notice("Cloud chats cannot send queued messages early.");
            }
            SendAction::ReviewDelivery => {
                return self.show_queue_notice(
                    "Press Esc to edit the last message or Up to review the queue.",
                );
            }
            SendAction::WaitForReceipt => {
                return self
                    .show_queue_notice("Wait for Codex to confirm delivery before sending again.");
            }
            SendAction::WaitForSteer => {
                return self.show_queue_notice("Wait for Codex to confirm the pending messages.");
            }
            SendAction::CancelReviewFirst => {
                return self.show_queue_notice("Press Ctrl+C to cancel the review first.");
            }
            SendAction::Drain => {
                self.combine_waiting_messages(/*include_pending*/ true);
                self.input_queue.recovered_queue = false;
                self.maybe_send_next_queued_input();
                self.refresh_pending_input_preview();
                self.request_redraw();
                return;
            }
            SendAction::Steer => {
                if self.can_steer_queue() {
                    self.dispatch_queued_input(/*steer*/ true);
                }
                return;
            }
            SendAction::InterruptSteers | SendAction::Interrupt => {}
        }
        let input = if action == SendAction::InterruptSteers {
            InterruptInput::Steers
        } else if self.composer_is_empty() {
            InterruptInput::Queue
        } else {
            let queued = self.input_queue.queued_user_messages.len();
            self.submit_draft(/*queue*/ true);
            if self.input_queue.queued_user_messages.len() != queued + 1 {
                return;
            }
            InterruptInput::Draft
        };
        self.requeue_image_submission();
        if !self.has_queued_follow_up_messages() && self.input_queue.pending_steers.is_empty() {
            return;
        }
        self.input_queue.submit_pending_steers_after_interrupt = true;
        if self.submit_op(AppCommand::interrupt()) {
            self.input_queue.fork.send_after_interrupt = Some(input);
            if input == InterruptInput::Draft {
                // Keep the draft recoverable while the server confirms the interruption.
                self.input_queue.queued_user_messages.rotate_right(1);
                self.input_queue
                    .queued_user_message_history_records
                    .rotate_right(1);
            }
            self.refresh_pending_input_preview();
            self.pause_active_goal_for_interrupt();
        } else {
            self.input_queue.submit_pending_steers_after_interrupt = false;
            self.input_queue.fork.send_after_interrupt = None;
        }
    }

    fn submit_draft(&mut self, queue: bool) {
        if self.composer_is_empty() {
            return;
        }
        let result = self.bottom_pane.submit_draft(queue);
        self.handle_composer_input_result(result, /*had_modal_or_popup*/ false);
    }

    /// Return whether Esc should stop the turn and send only Tab follow-ups.
    pub(in crate::chatwidget) fn esc_sends_follow_ups(&self, key: KeyEvent) -> bool {
        self.thread_params_mode != crate::ThreadParamsMode::Cloud
            && self.has_queued_follow_up_messages()
            && self.bottom_pane.should_interrupt_running_task(key)
    }

    pub(in crate::chatwidget) fn clear_interrupt_input(&mut self) {
        self.input_queue.fork.send_after_interrupt = None;
    }

    pub(in crate::chatwidget) fn sending_interrupt_steers(&self) -> bool {
        self.input_queue.fork.send_after_interrupt == Some(InterruptInput::Steers)
    }

    pub(in crate::chatwidget) fn sending_interrupt_draft(&self) -> bool {
        self.input_queue.fork.send_after_interrupt == Some(InterruptInput::Draft)
    }

    /// Keep unread steers for later without combining them with the draft.
    pub(in crate::chatwidget) fn send_interrupted_draft(&mut self) {
        while !self.input_queue.pending_steers.is_empty() {
            self.enqueue_rejected_steer();
        }
        self.maybe_send_next_queued_input();
        self.input_queue.fork.send_after_interrupt = None;
        self.refresh_pending_input_preview();
        self.request_redraw();
    }

    /// Return whether the completed interrupt should leave waiting messages queued to send.
    /// Combine them first if the user asked to send everything now.
    pub(in crate::chatwidget) fn prepare_follow_ups_after_interrupt(
        &mut self,
        requested: bool,
        reason: TurnAbortReason,
    ) -> bool {
        let combine =
            self.input_queue.fork.send_after_interrupt.take() == Some(InterruptInput::Queue);
        let interruption = recovery::Interruption {
            requested,
            user_interrupted: reason == TurnAbortReason::Interrupted,
            disconnected: self.thread_stream_disconnected,
            cloud: self.thread_params_mode == crate::ThreadParamsMode::Cloud,
            combine,
        };
        match interruption.follow_ups() {
            FollowUps::Recover => return false,
            FollowUps::Send => {}
            FollowUps::Combine => {
                self.combine_waiting_messages(/*include_pending*/ true);
                self.input_queue.recovered_queue = false;
            }
        }
        self.input_queue.pending_steers.is_empty() && self.has_queued_follow_up_messages()
    }

    fn can_steer_queue(&self) -> bool {
        self.waiting_input().can_steer(SteerRequest {
            running_or_admitted: self.turn_lifecycle.is_running_or_admitted(),
            recovered_answers: self.input_queue.recovered_answers,
            reviewing: self.review.is_review_mode,
            interrupt_pending: self.input_queue.submit_pending_steers_after_interrupt,
            first_can_combine: self
                .input_queue
                .queued_user_messages
                .front()
                .is_some_and(can_combine),
        })
    }

    /// Merge waiting messages up to the first queued command. Preserve large pastes.
    pub(in crate::chatwidget) fn combine_waiting_messages(&mut self, include_pending: bool) {
        let has_answers = self
            .input_queue
            .pending_steers
            .iter()
            .any(|steer| steer.source == UserMessageSource::QuestionAnswer);
        let queue = &mut self.input_queue;
        let Some(count) = waiting::combine_prefix(
            queue.queued_user_messages.iter(),
            |message| can_combine(message),
            include_pending,
            has_answers,
            !queue.rejected_steers_queue.is_empty(),
        ) else {
            return;
        };
        let pending_count = if include_pending {
            queue.pending_steers.len()
        } else {
            0
        };
        let mut messages: Vec<_> = queue
            .pending_steers
            .drain(..pending_count)
            .map(|steer| (steer.user_message, steer.history_record))
            .collect();
        let mut pending_pastes = Vec::new();
        let mut used_placeholders = HashSet::new();
        for row in queue.queued_user_messages.drain(..count) {
            let record = queue
                .queued_user_message_history_records
                .pop_front()
                .unwrap_or(UserMessageHistoryRecord::UserMessageText);
            let (message, pastes) = remap_colliding_paste_placeholders(
                row.user_message,
                row.pending_pastes,
                &mut used_placeholders,
            );
            pending_pastes.extend(pastes);
            messages.push((message, record));
        }
        if messages.is_empty() {
            return;
        }
        let (message, record) = merge_user_messages_with_history_record(messages);
        queue.queued_user_messages.push_front(QueuedUserMessage {
            pending_pastes,
            ..QueuedUserMessage::new(message, QueuedInputAction::Literal)
        });
        queue.queued_user_message_history_records.push_front(record);
    }

    fn split_off_queued_messages(
        &mut self,
        keep: impl Fn(&QueuedUserMessage) -> bool,
    ) -> Vec<(QueuedUserMessage, UserMessageHistoryRecord)> {
        let queue = &mut self.input_queue;
        let messages = std::mem::take(&mut queue.queued_user_messages);
        let records = std::mem::take(&mut queue.queued_user_message_history_records);
        let (kept, remaining) = waiting::partition_records(
            messages,
            records.into_iter(),
            || UserMessageHistoryRecord::UserMessageText,
            keep,
        );
        for (message, record) in remaining {
            queue.queued_user_messages.push_back(message);
            queue.queued_user_message_history_records.push_back(record);
        }
        kept
    }

    fn append_queued_messages(
        &mut self,
        messages: Vec<(QueuedUserMessage, UserMessageHistoryRecord)>,
    ) {
        for (message, record) in messages {
            self.input_queue.queued_user_messages.push_back(message);
            self.input_queue
                .queued_user_message_history_records
                .push_back(record);
        }
    }
}
