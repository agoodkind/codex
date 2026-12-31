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
