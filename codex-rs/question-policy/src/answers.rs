//! [ag] Reconcile pending answers with local drafts and receipts from other clients.

use std::collections::HashSet;

// AnsweredQuestion limits model-authored titles to this many bytes.
const MAX_RECOVERED_QUESTION_TITLE_BYTES: usize = 512;

pub fn valid_selection(pending: usize, selected: usize) -> bool {
    pending == 0 || selected < pending
}

pub fn should_save(seen: &HashSet<String>, answered: &HashSet<String>) -> bool {
    !seen.is_empty() || !answered.is_empty()
}

pub fn handled(
    receipts: &HashSet<String>,
    id: &str,
    parse: impl FnOnce(&str) -> Option<(String, String, usize)>,
) -> bool {
    !id.is_empty()
        && (receipts.contains(id)
            || parse(id).is_some_and(|(tool, source, _)| {
                tool == "request_user_input_async" && receipts.contains(&source)
            }))
}

pub fn matches_receipt(ids: &[String], question: &str, message: &str) -> bool {
    ids.iter().any(|id| id == question || id == message)
}

/// Preserve saved drafts when live events repeat a message during reconnect.
pub fn merge_pending<Page>(
    saved: &mut Vec<Page>,
    seen: &mut HashSet<String>,
    incoming: Vec<Page>,
    incoming_seen: HashSet<String>,
    message_id: impl Fn(&Page) -> &str,
) {
    saved.extend(
        incoming
            .into_iter()
            .filter(|page| !seen.contains(message_id(page))),
    );
    seen.extend(incoming_seen);
}

pub struct Question<'a> {
    pub id: &'a str,
    pub turn: &'a str,
    pub title: &'a str,
}

pub struct Skip {
    pub question_id: String,
    pub turn_id: String,
    pub reply: String,
}

pub fn skip<Page>(
    pages: &[Page],
    selected: usize,
    question: impl FnOnce(&Page) -> Question<'_>,
    render: impl FnOnce(&str, &str, &str) -> String,
) -> Option<Skip> {
    let page = question(pages.get(selected)?);
    Some(Skip {
        question_id: page.id.to_owned(),
        turn_id: page.turn.to_owned(),
        reply: render(
            page.id,
            page.title,
            "The user skipped this question without selecting an option.",
        ),
    })
}

pub fn recovered_draft(
    title: &str,
    answer: &str,
    quote_sanitized_title: impl FnOnce(&str) -> String,
) -> Option<String> {
    let answer = answer.trim();
    if answer.is_empty() {
        return None;
    }
    let end = title.floor_char_boundary(MAX_RECOVERED_QUESTION_TITLE_BYTES);
    let mut quoted = quote_sanitized_title(&title[..end]);
    if end < title.len() {
        quoted.push('…');
    }
    Some(format!("{quoted}\n\n{answer}"))
}

#[cfg(test)]
mod tests;
