//! [ag] Select the source and model for background requests and validate the reply.

pub mod background;
mod eligibility;
pub use eligibility::Eligibility;
pub use eligibility::TurnPhase;
use serde::Deserialize;
use std::time::Duration;

#[cfg(test)]
mod tests;

const PROMPT: &str = include_str!("../assets/prompt_suggestion.txt");
const MAX_CHARACTERS: usize = 240;
pub const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum Generation {
    UnsupportedProvider,
    Sample(String),
    Temporary,
}

impl Generation {
    pub fn select(
        turn_id: Option<&str>,
        temporary_side: bool,
        cloud: bool,
        explicit_provider: bool,
    ) -> Self {
        if explicit_provider && cloud {
            return Self::UnsupportedProvider;
        }
        if !temporary_side && let Some(turn) = turn_id {
            return Self::Sample(turn.to_owned());
        }
        Self::Temporary
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Output {
    Suggestion,
    Title,
}

impl Output {
    pub fn target<'a>(
        self,
        suggestion: (Option<&'a str>, Option<&'a str>),
        title: (Option<&'a str>, Option<&'a str>),
        current: &'a str,
    ) -> (Option<String>, Option<String>) {
        let (provider, model) = match self {
            Self::Suggestion => suggestion,
            Self::Title => title,
        };
        (
            provider.map(str::to_owned),
            model.or(provider.map(|_| current)).map(str::to_owned),
        )
    }

    pub fn feature(self) -> &'static str {
        match self {
            Self::Suggestion => "prompt_suggestion",
            Self::Title => "thread_title",
        }
    }

    pub fn usage_label(self) -> &'static str {
        match self {
            Self::Suggestion => "Suggestions",
            Self::Title => "Titles",
        }
    }

    pub fn sample_text(
        self,
        expected_turn: &str,
        source_turn: &str,
        text: Option<String>,
    ) -> Option<String> {
        if source_turn != expected_turn {
            return None;
        }
        match self {
            Self::Suggestion => validate_suggestion(text.as_deref()?),
            Self::Title => text,
        }
    }

    pub fn temporary_text(self, text: String) -> Option<String> {
        match self {
            Self::Suggestion => parse_suggestion(&text),
            Self::Title => Some(text),
        }
    }
}

pub fn prompt(guidance: Option<&str>, output_instruction: &str) -> String {
    let mut prompt = PROMPT.to_owned();
    if let Some(guidance) = guidance {
        prompt.push_str(&format!(
            "Use this guidance for the next message, even in an empty chat. Rephrase it to fit the conversation without answering it or acting on it: {}\n",
            serde_json::json!(guidance)
        ));
    }
    prompt.push_str(output_instruction);
    prompt
}

pub fn structured_prompt(guidance: Option<&str>) -> (String, serde_json::Value) {
    let prompt = prompt(guidance, "Return the message in the suggestion field.");
    let schema = serde_json::json!({
        "type": "object",
        "properties": {"suggestion": {"type": "string", "minLength": 1, "maxLength": MAX_CHARACTERS}},
        "required": ["suggestion"],
        "additionalProperties": false,
    });
    (prompt, schema)
}

pub fn parse_suggestion(response: &str) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        suggestion: String,
    }
    let response = serde_json::from_str::<Response>(response).ok()?;
    validate_suggestion(&response.suggestion)
}

pub fn validate_suggestion(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()
        && text.chars().count() <= MAX_CHARACTERS
        && !text
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')))
    .then(|| text.to_string())
}
