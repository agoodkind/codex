//! Keep daemon and terminal response budgets identical.

#[cfg(test)]
pub(super) use codex_chat_tools::response::MAX_RESPONSE_BYTES;
pub(super) use codex_chat_tools::response::serialize;
#[cfg(test)]
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

#[cfg(test)]
#[path = "dynamic_tools_response_tests.rs"]
mod tests;
