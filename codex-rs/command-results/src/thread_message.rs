use serde_json::Value;

pub struct ThreadMessage<'a> {
    pub target: &'a str,
    pub prompt: &'a str,
}

impl<'a> ThreadMessage<'a> {
    pub fn from_invocation(server: &str, tool: &str, arguments: &'a Value) -> Option<Self> {
        if !matches!(server, "codex_threads" | "codex_tui" | "codex_app")
            || tool != "send_message_to_thread"
        {
            return None;
        }
        Some(Self {
            target: arguments.get("threadId")?.as_str()?,
            prompt: arguments.get("prompt")?.as_str()?,
        })
    }
}

/// A receipt without a queue flag confirms immediate delivery.
pub fn thread_receipt(id: &str, receipt: &Value) -> Option<bool> {
    if receipt.get("threadId")?.as_str()? != id {
        return None;
    }
    match receipt.get("queued") {
        Some(value) => value.as_bool(),
        None => Some(false),
    }
}
