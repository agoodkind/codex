//! [ag] Fork additions to `state`.

use super::*;
use crate::history_cell::sanitize_user_text;
use codex_context_fragments::AnsweredQuestion;
use codex_context_fragments::ContextualUserFragment;
use codex_utils_string::take_bytes_at_char_boundary;

// Match the model-authored title budget used by AnsweredQuestion.
const MAX_RECOVERED_QUESTION_TITLE_BYTES: usize = 512;

impl AsyncQuestions {
    pub(in crate::bottom_pane::async_questions) fn skip_current(&mut self) {
        let Some(question) = self.current_answer() else {
            return;
        };
        let Some(reply) = AnsweredQuestion::new(
            &question.question_id,
            &question.question.title,
            "The user skipped this question without selecting an option.",
        )
        .render()
        .into_text() else {
            unreachable!("AnsweredQuestion always renders text");
        };
        let turn_id = question.turn_id.clone();
        let question_id = question.question_id.clone();
        self.resolve_answers(&[question_id]);
        self.skipped = Some((turn_id, reply));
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
            .filter_map(PendingQuestion::recovered_draft)
            .collect()
    }
}

impl PendingQuestion {
    fn recovered_draft(&self) -> Option<String> {
        let answer = self.draft.text_with_pending();
        let answer = answer.trim();
        if answer.is_empty() {
            return None;
        }

        let title = &self.question.title;
        let prefix = take_bytes_at_char_boundary(title, MAX_RECOVERED_QUESTION_TITLE_BYTES);
        let sanitized = sanitize_user_text(prefix.into());
        let mut quoted = codex_context_fragments::AnsweredQuestion::quoted_question(&sanitized);
        if prefix.len() < title.len() {
            quoted.push('…');
        }
        Some(format!("{quoted}\n\n{answer}"))
    }
}
