//! [ag] Read the chat transcript using the display parser for marked delegations.

use codex_app_server_protocol::Thread;
use codex_app_server_protocol::Turn;
pub(super) use codex_chat_tools::response::MAX_ERROR_CHARS;
pub(super) use codex_chat_tools::response::READ_ITEMS_PER_TURN;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) use codex_chat_tools::response::delegated_prompt;
pub(super) use codex_chat_tools::response::list;
pub(super) use codex_chat_tools::response::page;
pub(super) use codex_chat_tools::response::serialize;
pub(super) use codex_chat_tools::response::truncate;
use serde_json::Value;

// A path such as /root/audit can identify a different worker in each chat.
pub(super) fn main_worker_targets(result: &mut Value) {
    for turn in result["turns"].as_array_mut().into_iter().flatten() {
        for item in turn["items"].as_array_mut().into_iter().flatten() {
            if item["type"] == "subAgentActivity"
                && let Some(id) = item["agentThreadId"].as_str()
            {
                item["target"] = Value::String(format!("main:{id}"));
            }
        }
    }
}

pub(super) fn read(
    thread: &Thread,
    turns: &[Turn],
    next_cursor: Option<String>,
    turn_limit: u32,
    include_outputs: bool,
    output_chars: usize,
) -> Value {
    codex_chat_tools::response::read(
        thread,
        turns,
        next_cursor,
        turn_limit,
        include_outputs,
        output_chars,
        codex_state::delegation_input,
    )
}
