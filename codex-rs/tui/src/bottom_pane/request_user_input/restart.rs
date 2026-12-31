//! [ag] Preserve the unfinished user question across a terminal restart.

use super::*;
use codex_restart_policy::Form;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedForm {
    thread: ThreadId,
    request: RequestId,
    questions: Vec<ToolRequestUserInputQuestion>,
    answers: Vec<AnswerState>,
    current: usize,
    cursor: usize,
    focus: Focus,
    confirm: Option<ScrollState>,
    snoozed: bool,
    elapsed: Duration,
}

impl RequestUserInputOverlay {
    pub(super) fn capture_restart_form(&self) -> Option<SavedForm> {
        let mut answers = self.answers.clone();
        let answer = answers.get_mut(self.current_idx)?;
        let draft = self.capture_composer_draft();
        if answer.draft != draft {
            answer.answer_committed = false;
            answer.draft = draft;
        }
        Some(SavedForm {
            thread: self.request.thread_id,
            request: self.request.request_id.clone(),
            questions: self.request.questions.clone(),
            answers,
            current: self.current_idx,
            cursor: self.composer.current_cursor(),
            focus: self.focus,
            confirm: self.confirm_unanswered,
            snoozed: self.auto_resolution_snoozed,
            elapsed: self.request_started_at.elapsed(),
        })
    }

    pub(super) fn apply_restart_form(&mut self, saved: &SavedForm) -> bool {
        let current = Form {
            key: (self.request.thread_id, &self.request.request_id),
            fields: &self.request.questions,
            answers: self.answers.len(),
        };
        let previous = Form {
            key: (saved.thread, &saved.request),
            fields: &saved.questions,
            answers: saved.answers.len(),
        };
        if !current.can_restore(previous, saved.current) {
            return false;
        }
        self.answers.clone_from(&saved.answers);
        self.current_idx = saved.current;
        self.focus = saved.focus;
        self.confirm_unanswered = saved.confirm;
        self.auto_resolution_snoozed = saved.snoozed;
        if let Some(started) = Instant::now().checked_sub(saved.elapsed) {
            self.request_started_at = started;
        }
        self.restore_current_draft();
        self.composer.set_current_cursor(saved.cursor);
        true
    }
}
