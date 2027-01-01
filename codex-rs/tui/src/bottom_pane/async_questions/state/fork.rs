//! [ag] Fork additions to `state`.

use super::*;
use crate::history_cell::sanitize_user_text;
use codex_context_fragments::AnsweredQuestion;
use codex_context_fragments::ContextualUserFragment;
use codex_question_policy::answers::Question;

impl AsyncQuestions {
    pub(in crate::bottom_pane::async_questions) fn skip_current(&mut self) {
        let Some(skip) = answers::skip(
            &self.state.pending,
            self.state.current_idx,
            |page| Question {
                id: &page.question_id,
                turn: &page.turn_id,
                title: &page.question.title,
            },
            |id, title, answer| {
                let Some(reply) = AnsweredQuestion::new(id, title, answer)
                    .render()
                    .into_text()
                else {
                    unreachable!("AnsweredQuestion always renders text");
                };
                reply
            },
        ) else {
            return;
        };
        self.resolve_answers(&[skip.question_id]);
        self.skipped = Some((skip.turn_id, skip.reply));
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
                answers::matches_receipt(ids, &question.question_id, &question.message_id)
            })
            .filter_map(PendingQuestion::recovered_draft)
            .collect()
    }
}

impl PendingQuestion {
    fn recovered_draft(&self) -> Option<String> {
        answers::recovered_draft(
            &self.question.title,
            &self.draft.text_with_pending(),
            |title| AnsweredQuestion::quoted_question(&sanitize_user_text(title.into())),
        )
    }
}
