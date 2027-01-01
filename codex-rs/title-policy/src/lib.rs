//! [ag] Decide when to review an automatic title and which replies to accept.

use serde::Deserialize;
use serde::Serialize;
use serde_json::json;

#[cfg(test)]
mod tests;

pub const TITLE_PATTERN: &str = "^[a-z0-9]+(-[a-z0-9]+){2,4}$";

const REVIEW_INTERVAL: u64 = 5;

#[derive(Default, Serialize, Deserialize)]
enum Format {
    #[default]
    #[serde(rename = "v1")]
    V1,
}

#[derive(Default, Serialize, Deserialize)]
struct SavedProgress {
    #[serde(default)]
    version: Format,
    generated_title: Option<String>,
    completed: u64,
    last_turn: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Progress {
    saved: SavedProgress,
    #[serde(skip)]
    review_due: bool,
}

impl Progress {
    pub fn saved(&mut self, generated_title: Option<String>) {
        if generated_title.is_none() {
            self.review_due = false;
        }
        self.saved.generated_title = generated_title;
    }

    /// Count a completed turn once. A plan can arrive before the initial title.
    pub fn record(
        &mut self,
        turn_id: String,
        proposed_plan: bool,
        waiting_for_title: bool,
    ) -> bool {
        if self.saved.last_turn.as_ref() == Some(&turn_id) {
            return false;
        }
        if self.saved.generated_title.is_none() && !waiting_for_title {
            return false;
        }
        self.saved.last_turn = Some(turn_id);
        self.saved.completed += 1;
        self.review_due = proposed_plan || self.saved.completed.is_multiple_of(REVIEW_INTERVAL);
        true
    }

    pub fn take_review(&mut self, waiting_for_title: bool) -> Option<(String, String)> {
        if waiting_for_title || !std::mem::take(&mut self.review_due) {
            return None;
        }
        Some((
            self.saved.last_turn.clone()?,
            self.saved.generated_title.clone()?,
        ))
    }
}

pub fn instructions(max_chars: usize) -> String {
    format!(
        "Write a title for the main task. Use 3 to 5 words and separate them with single hyphens. \
         Use only lowercase letters a-z and digits 0-9. Keep the title within \
         {max_chars} characters, including hyphens. Examples include fix-login-timeout, \
         debug-ipv6-dns-failures, and fix-duplicate-email-delivery-bug. Do not answer the request."
    )
}

// [ag] Use the model context already available to the sampler.
pub fn rename_prompt(max_chars: usize, current_title: Option<&str>) -> String {
    let change = current_title.map_or_else(String::new, |title| {
        format!(
            " Choose wording different from the current title {}.",
            json!(title)
        )
    });
    format!(
        "{} Prioritize the current task and latest substantive user request, even if earlier topics occupy most of the conversation.{change} Return only a JSON object with a single string field called title.",
        instructions(max_chars)
    )
}

// [ag] Review the topic without rewriting a recognizable title for style.
pub fn review_prompt(max_chars: usize, current_title: &str) -> String {
    format!(
        "{}\nCurrent title: {}\n\
         Replace the current title if it breaks the format above, is inaccurate, or the main task \
         has changed. Replace a vague title when the task becomes clearer. Otherwise return the \
         current title exactly, even after follow-up questions or brief detours. \
         Return only a JSON object with a single string field called title.",
        instructions(max_chars),
        json!(current_title)
    )
}

/// Keep the existing character check for providers that return Unicode titles.
pub fn validate(title: String, max_chars: usize) -> Option<String> {
    if title.chars().count() > max_chars {
        return None;
    }
    let mut word_count = 0;
    for word in title.split('-') {
        word_count += 1;
        if word.is_empty()
            || !word
                .chars()
                .all(|c| c.is_alphanumeric() && !c.is_uppercase())
        {
            return None;
        }
    }
    (3..=5).contains(&word_count).then_some(title)
}

pub enum RenameReadiness {
    Stale,
    WaitingForWorkspace,
    ProviderUnavailable,
    Ready,
}

pub fn rename_readiness(
    current_thread: bool,
    model_available: bool,
    workspace_pending: bool,
) -> RenameReadiness {
    if !current_thread {
        RenameReadiness::Stale
    } else if model_available {
        RenameReadiness::Ready
    } else if workspace_pending {
        RenameReadiness::WaitingForWorkspace
    } else {
        RenameReadiness::ProviderUnavailable
    }
}

pub fn has_rename_context<Context>(latest_turn: Option<&Context>, inherited: bool) -> bool {
    latest_turn.is_some() || inherited
}

pub fn can_review_checkpoint(
    deferred: bool,
    expected_title: &str,
    current_title: Option<&str>,
    background_model_available: bool,
    read_only: bool,
) -> bool {
    (deferred || current_title == Some(expected_title)) && background_model_available && !read_only
}
