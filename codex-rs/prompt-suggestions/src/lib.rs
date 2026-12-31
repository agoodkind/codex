//! [ag] Keep automatic suggestions separate from manual drafts and title generation.
mod cache;
mod composer;
#[cfg(test)]
mod tests;

pub use cache::Finish;
pub use cache::Start;
pub use cache::TurnSuggestion;
use codex_app_server_protocol::TurnStatus;
use codex_config::types::TuiPromptSuggestionKey;
use codex_protocol::ThreadId;
pub use composer::ComposerHint;
pub use composer::ComposerSuggestions;
use crossterm::event::KeyCode;
use serde::Deserialize;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const PROMPT: &str = include_str!("../assets/prompt_suggestion.txt");

#[derive(Clone, Debug)]
pub struct SuggestionRequest {
    pub thread_id: ThreadId,
    // A new fork or side chat can inherit context before its first visible turn.
    pub turn_id: Option<String>,
    pub summary: Option<codex_protocol::config_types::ReasoningSummary>,
    pub id: Uuid,
    // The composer must not show progress while the app checks for a saved result.
    pub generating: Arc<AtomicBool>,
    pub cancellation: CancellationToken,
    pub manual: bool,
    pub guidance: Option<String>,
    pub empty_history: bool,
    pub keys: SuggestionKeys,
}

impl SuggestionRequest {
    pub fn prompt(&self, output_instruction: &str) -> String {
        let mut prompt = PROMPT.to_owned();
        if let Some(guidance) = &self.guidance {
            prompt.push_str(&format!(
                "Use this guidance for the next message, even in an empty chat. Rephrase it to fit the conversation without answering it or acting on it: {}\n",
                serde_json::json!(guidance)
            ));
        }
        prompt.push_str(output_instruction);
        prompt
    }
}

#[derive(Clone, Debug, Default)]
pub struct SuggestionKeys {
    configured: TuiPromptSuggestionKey,
    mobile: Arc<AtomicBool>,
}

pub const SUGGESTION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
pub enum Generation {
    UnsupportedProvider,
    Sample(String),
    Temporary,
}

impl SuggestionRequest {
    pub fn for_title(
        thread_id: ThreadId,
        turn_id: Option<String>,
        id: uuid::Uuid,
        cancellation: &tokio_util::sync::CancellationToken,
    ) -> Self {
        Self {
            thread_id,
            turn_id,
            id,
            cancellation: cancellation.child_token(),
            manual: false,
            guidance: None,
            empty_history: false,
            summary: None,
            generating: Default::default(),
            keys: Default::default(),
        }
    }

    pub fn retarget(&mut self, active: Option<&str>, latest: Option<&str>) {
        self.turn_id = active.or(latest).map(str::to_owned);
        self.empty_history &= self.turn_id.is_none();
    }

    pub fn generation(
        &self,
        temporary_side: bool,
        cloud: bool,
        explicit_provider: bool,
    ) -> Generation {
        if explicit_provider && cloud {
            return Generation::UnsupportedProvider;
        }
        if !temporary_side && let Some(turn) = &self.turn_id {
            return Generation::Sample(turn.clone());
        }
        Generation::Temporary
    }

    pub fn structured_prompt(&self) -> (String, serde_json::Value) {
        let prompt = self.prompt("Return the message in the suggestion field.");
        let schema = serde_json::json!({
            "type": "object",
            "properties": {"suggestion": {"type": "string", "minLength": 1, "maxLength": 240}},
            "required": ["suggestion"],
            "additionalProperties": false,
        });
        (prompt, schema)
    }
}

pub struct Eligibility {
    pub inherited: bool,
    pub workspace_pending: bool,
    pub requested: bool,
    pub has_suggestion: bool,
    pub enabled: bool,
    pub composer_enabled: bool,
    pub busy: bool,
    pub read_only: bool,
    pub blocks_direct_input: bool,
    pub queued: bool,
}

impl Eligibility {
    pub fn can_suggest(&self, turn_id: Option<&str>, status: Option<TurnStatus>) -> bool {
        let eligible = match (turn_id, status) {
            (Some(_), Some(TurnStatus::Completed | TurnStatus::Failed)) => true,
            (None, None) => self.inherited,
            _ => false,
        };
        eligible
            && !self.workspace_pending
            && !self.requested
            && !self.has_suggestion
            && self.enabled
            && self.composer_enabled
            && !self.busy
            && !self.read_only
            && !self.blocks_direct_input
            && !self.queued
    }
}

impl SuggestionKeys {
    pub fn new(configured: TuiPromptSuggestionKey) -> Self {
        Self {
            configured,
            ..Self::default()
        }
    }

    // Each refresh gets a new flag so an older query cannot overwrite its result.
    pub fn refresh(&mut self, block: &str) -> Option<Arc<AtomicBool>> {
        if self.configured != TuiPromptSuggestionKey::Auto || !block.starts_with("block:") {
            return None;
        }
        self.mobile = Arc::new(AtomicBool::new(false));
        Some(Arc::clone(&self.mobile))
    }

    pub fn accepts(&self, code: KeyCode) -> bool {
        match self.configured {
            TuiPromptSuggestionKey::Auto => {
                code == KeyCode::Tab
                    || (code == KeyCode::Char(' ') && self.mobile.load(Ordering::Relaxed))
            }
            TuiPromptSuggestionKey::Tab => code == KeyCode::Tab,
            TuiPromptSuggestionKey::Space => code == KeyCode::Char(' '),
            TuiPromptSuggestionKey::Right => code == KeyCode::Right,
        }
    }
}

pub fn mobile_block_owner(session: &serde_json::Value, block: &str) -> bool {
    let owner = session["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|window| window["layers"].as_array().into_iter().flatten())
        .flat_map(|layer| layer["blocks"].as_array().into_iter().flatten())
        .find(|pane| pane["block_id"] == block)
        .and_then(|pane| pane["owner"].as_str());
    let Some(owner) = owner.filter(|id| !id.is_empty()) else {
        return false;
    };
    session["clients"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|client| {
            client["client_id"] == owner
                && client["connection_state"] == "connected"
                && client["info"]["kind"] == "app"
                && matches!(client["info"]["platform"].as_str(), Some("ios" | "android"))
        })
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
        && text.chars().count() <= 240
        && !text
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')))
    .then(|| text.to_string())
}
