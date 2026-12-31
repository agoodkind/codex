//! [ag] Preserve the unfinished MCP form across a terminal restart.

use super::*;
use codex_restart_policy::Form;

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SavedForm {
    thread: ThreadId,
    request: AppServerRequestId,
    server: String,
    fields: Vec<String>,
    answers: Vec<McpServerElicitationAnswerState>,
    current: usize,
    cursor: usize,
    error: Option<String>,
}

impl McpServerElicitationOverlay {
    pub(super) fn capture_restart_form(&self) -> SavedForm {
        let mut answers = self.answers.clone();
        if !self.current_field_is_select()
            && let Some(answer) = answers.get_mut(self.current_idx)
        {
            let draft = self.capture_composer_draft();
            if draft != answer.draft {
                answer.answer_committed = false;
                answer.draft = draft;
            }
        }
        SavedForm {
            thread: self.request.thread_id,
            request: self.request.request_id.clone(),
            server: self.request.server_name.clone(),
            fields: self
                .request
                .fields
                .iter()
                .map(|field| field.id.clone())
                .collect(),
            answers,
            current: self.current_idx,
            cursor: self.composer.current_cursor(),
            error: self.validation_error.clone(),
        }
    }

    pub(super) fn apply_restart_form(&mut self, saved: &SavedForm) -> bool {
        let current = Form {
            key: (
                self.request.thread_id,
                &self.request.request_id,
                &self.request.server_name,
            ),
            fields: self.request.fields.iter().map(|field| &field.id),
            answers: self.answers.len(),
        };
        let previous = Form {
            key: (saved.thread, &saved.request, &saved.server),
            fields: &saved.fields,
            answers: saved.answers.len(),
        };
        if !current.can_restore(previous, saved.current) {
            return false;
        }
        self.answers.clone_from(&saved.answers);
        self.current_idx = saved.current;
        self.validation_error.clone_from(&saved.error);
        self.restore_current_draft();
        self.composer.set_current_cursor(saved.cursor);
        true
    }
}
