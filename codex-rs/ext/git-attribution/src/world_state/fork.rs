//! [ag] Track the active co-author across turns and saved conversations.
use super::ENABLED_INSTRUCTIONS;
use codex_model_provider::GitCoAuthor;
use serde_json::Value;

#[cfg(test)]
mod tests; // [ag]

const DEFAULT_TRAILER: &str = "Co-authored-by: Codex <noreply@openai.com>";

pub(super) struct Attribution {
    pub(super) snapshot: Value,
    pub(super) trailer: String,
}

impl Attribution {
    pub(super) fn new(enabled: bool, author: Option<&GitCoAuthor>) -> Self {
        let trailer = match author {
            Some(author) if enabled => format!("Co-authored-by: {}", author.as_str()),
            _ => DEFAULT_TRAILER.to_owned(),
        };
        // Earlier releases stored only the workspace setting.
        let snapshot = if trailer == DEFAULT_TRAILER {
            Value::Bool(enabled)
        } else {
            Value::String(trailer.clone())
        };
        Self { snapshot, trailer }
    }

    pub(super) fn instructions(&self) -> String {
        ENABLED_INSTRUCTIONS.replace(DEFAULT_TRAILER, &self.trailer)
    }
}
