//! [ag] Fork additions to `state`.

use super::*;

impl AsyncQuestions {
    pub(in crate::bottom_pane::async_questions) fn skip_current(&mut self) {
        let Some(question) = self.current_answer() else {
            return;
        };
        let reply = AnsweredQuestion::new(
            &question.question_id,
            &question.question.title,
            "The user skipped this question without selecting an option.",
        )
        .render()
        .into_text()
        .expect("question replies contain text");
        let turn_id = question.turn_id.clone();
        self.resolve_answers(&[question.question_id.clone()]);
        self.submission = Some(QuestionSubmission::Skip { turn_id, reply });
    }

    /// An older client can answer the whole batch at once. Keep any local drafts for
    /// the other questions visible when a reconnect reconciles that reply.
    pub(crate) fn answered_drafts(&mut self, ids: &[String]) -> Vec<String> {
        if ids.is_empty() {
            return vec![];
        }
        self.save_current_draft();
        self.state
            .pending
            .iter()
            .filter(|question| {
                ids.contains(&question.message_id) || ids.contains(&question.question_id)
            })
            .filter_map(|question| {
                let text = question.draft.text_with_pending();
                let text = text.trim();
                if text.is_empty() {
                    return None;
                }
                let title =
                    codex_utils_string::take_bytes_at_char_boundary(&question.question.title, 512);
                let title = crate::history_cell::sanitize_user_text(title.into());
                Some(format!(
                    "{}\n\n{text}",
                    AnsweredQuestion::quoted_question(&title)
                ))
            })
            .collect()
    }
}
