//! [ag] Apply fork actions at the corresponding turn and item boundaries.

use super::*;

impl ChatWidget {
    pub(super) fn restore_completed_questions(&mut self, turn_id: &str, item: &ThreadItemPayload) {
        // A completion may be the first notification containing these questions.
        if let ThreadItemPayload::AgentMessage {
            id,
            questions: Some(questions),
            ..
        } = item
        {
            self.restore_async_questions(turn_id, id, questions);
        }
    }

    pub(super) fn notify_title_review(&self, turn: &Turn, live_turn: bool) {
        if live_turn
            && !self.is_read_only_view()
            && let Some(thread_id) = self.thread_id()
        {
            let proposed_plan = self.transcript.saw_plan_item_this_turn
                || turn
                    .item_payloads()
                    .any(|item| matches!(item, ThreadItemPayload::Plan { .. }));
            self.app_event_tx.send(AppEvent::TitleTurnCompleted {
                thread_id,
                turn_id: turn.id.clone(),
                proposed_plan,
            });
        }
    }

    pub(super) fn show_update_interruption(
        &mut self,
        reason: TurnAbortReason,
        turn: &Turn,
        replay_kind: Option<ReplayKind>,
    ) {
        if self.recovery_source(&turn.id) {
            return;
        }
        if reason == TurnAbortReason::DaemonUpdate
            && let Some(cell) = self.update_interruption_cell(turn)
        {
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            if replay_kind.is_none()
                || self
                    .thread_id()
                    .and_then(crate::fork_update::reconnecting_turn)
                    .as_ref()
                    == cell.0.as_ref()
            {
                crate::fork_update::show_daemon_completion(cell, &self.frame_requester);
            }
            #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
            self.add_to_history(cell);
        }
    }

    pub(super) fn finish_turn_suggestion(
        &mut self,
        live_turn: bool,
        turn_id: String,
        status: TurnStatus,
    ) {
        // A background chat can request a suggestion only for a live turn.
        if live_turn {
            self.reconcile_prompt_suggestion(Some(turn_id), Some(status), None);
        }
    }

    pub(super) fn finish_reasoning_timing(&mut self, notification: &ItemCompletedNotification) {
        if matches!(
            notification.item.payload,
            ThreadItemPayload::Reasoning { .. }
        ) {
            self.transcript.reasoning.timing(
                notification.item.started_at_ms,
                Some(notification.completed_at_ms),
            );
        }
    }
}

pub(super) struct TurnCompletionEffects {
    pub(super) current: bool,
    pub(super) save_questions: bool,
    pub(super) restore_items: bool,
}

impl TurnCompletionEffects {
    pub(super) fn new(replay: Option<ReplayKind>, current_turn: bool, finished: bool) -> Self {
        let live = replay.is_none();
        let current = live && current_turn;
        Self {
            current,
            save_questions: current && finished,
            restore_items: live && finished,
        }
    }
}
