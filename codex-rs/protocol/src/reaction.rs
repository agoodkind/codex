//! [ag] The terminal opts in per message. Core consumes this key before provider requests.

use serde::Deserialize;
use serde::Serialize;

pub const METADATA_KEY: &str = "codex_tui_agent_reactions";
pub const TOOL_NAME: &str = "react_to_message";
pub const NAMESPACE: &str = "message_user";
pub const ITEM_PREFIX: &str = "reaction:";

/// Core chooses the target and saves the result separately from assistant text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reaction {
    pub client_id: String,
    pub emoji: String,
}
