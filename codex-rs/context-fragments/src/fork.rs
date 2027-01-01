use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::input_text;

pub fn chat_fork_instruction() -> ResponseItem {
    ResponseInputItem::Message {
        role: "developer".to_string(),
        content: vec![input_text(
            "This chat is a fork of another conversation. The original chat may still be working on its task. Do not resume prior work unless the user explicitly asks in this chat. Working on the same task could cause conflicts.".to_string(),
        )],
        phase: None,
    }
    .into()
}
