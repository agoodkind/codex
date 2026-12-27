// [ag] Check the Rex pane owner for automatic Space acceptance.
//! Only an explicit /suggest request inserts a draft.
//! The app owns generation. A composer can detach while the request continues.

use codex_config::types::TuiPromptSuggestionKey;
use codex_protocol::ThreadId;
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
pub(crate) struct SuggestionRequest {
    pub(crate) thread_id: ThreadId,
    // A new fork or side chat can inherit context before its first visible turn.
    pub(crate) turn_id: Option<String>,
    pub(crate) summary: Option<codex_protocol::config_types::ReasoningSummary>,
    pub(crate) id: Uuid,
    // The composer must not show progress while the app checks for a saved result.
    pub(crate) generating: Arc<AtomicBool>,
    pub(crate) cancellation: CancellationToken,
    pub(crate) manual: bool,
    pub(crate) guidance: Option<String>,
    pub(crate) empty_history: bool,
    pub(crate) keys: SuggestionKeys,
}

impl SuggestionRequest {
    pub(crate) fn prompt(&self, output_instruction: &str) -> String {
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
pub(crate) struct SuggestionKeys {
    configured: TuiPromptSuggestionKey,
    mobile: Arc<AtomicBool>,
}

impl SuggestionKeys {
    pub(crate) fn resolve(
        configured: TuiPromptSuggestionKey,
        cancellation: CancellationToken,
    ) -> Self {
        let mut keys = Self {
            configured,
            ..Self::default()
        };
        keys.refresh_owner(cancellation);
        keys
    }

    pub(crate) fn refresh_owner(&mut self, cancellation: CancellationToken) {
        if self.configured == TuiPromptSuggestionKey::Auto
            && let Ok(block) = std::env::var("REX_BLOCK")
            && block.starts_with("block:")
        {
            self.mobile = Arc::new(AtomicBool::new(false));
            let mobile = Arc::clone(&self.mobile);
            tokio::spawn(async move {
                let output = tokio::process::Command::new("rex")
                    .args(["session", "inspect", &block, "--json", "--autostart=false"])
                    .kill_on_drop(true)
                    .output();
                tokio::select! {
                    _ = cancellation.cancelled() => {}
                    result = tokio::time::timeout(Duration::from_secs(1), output) => {
                        if let Ok(Ok(output)) = result
                            && output.status.success()
                            && let Ok(session) = serde_json::from_slice(&output.stdout)
                        {
                            mobile.store(mobile_block_owner(&session, &block), Ordering::Relaxed);
                        } else {
                            tracing::debug!("Rex could not confirm the pane owner. Only Tab accepts suggestions.");
                        }
                    }
                }
            });
        }
    }

    pub(crate) fn accepts(&self, code: KeyCode) -> bool {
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

fn mobile_block_owner(session: &serde_json::Value, block: &str) -> bool {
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

#[cfg(test)]
#[test]
fn ag_auto_accepts_space_only_for_the_connected_mobile_owner() {
    let keys = SuggestionKeys::default();
    for (platform, state, expected) in [
        ("ios", "connected", true),
        ("android", "connected", true),
        ("macos", "connected", false),
        ("ios", "disconnected", false),
    ] {
        let session = serde_json::json!({
            "clients": [
                {"client_id": "other", "connection_state": "connected", "info": {"kind": "app", "platform": "ios"}},
                {"client_id": "owner", "connection_state": state, "info": {"kind": "app", "platform": platform}}
            ],
            "windows": [{"layers": [{"blocks": [
                {"block_id": "block:other", "owner": "other"},
                {"block_id": "block:current", "owner": "owner"}
            ]}]}]
        });
        keys.mobile.store(
            mobile_block_owner(&session, "block:current"),
            Ordering::Relaxed,
        );
        assert!(keys.accepts(KeyCode::Tab));
        assert_eq!(keys.accepts(KeyCode::Char(' ')), expected);
        assert!(!mobile_block_owner(&session, "block:missing"));
    }
}

pub(crate) struct PromptSuggestion {
    pub(crate) request: SuggestionRequest,
    pub(crate) text: Option<String>,
}

pub(crate) fn parse_suggestion(response: &str) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Response {
        suggestion: String,
    }
    let response = serde_json::from_str::<Response>(response).ok()?;
    validate_suggestion(&response.suggestion)
}

pub(crate) fn validate_suggestion(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()
        && text.chars().count() <= 240
        && !text
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')))
    .then(|| text.to_string())
}
