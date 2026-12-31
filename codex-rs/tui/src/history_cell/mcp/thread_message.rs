use super::McpToolCallCell;
use crate::history_cell::thread_message::Message;
use serde_json::Value;

impl McpToolCallCell {
    pub(crate) fn is_thread_message(&self) -> bool {
        self.message_heading.is_some()
    }

    pub(crate) fn chat_message(&self) -> Option<&Message> {
        self.message_heading.as_ref()
    }

    pub(super) fn message_label(&self) -> Option<Message> {
        let inv = &self.invocation;
        if !matches!(
            inv.server.as_str(),
            "codex_threads" | "codex_tui" | "codex_app"
        ) || inv.tool != "send_message_to_thread"
        {
            return None;
        }
        let id = inv.arguments.as_ref()?.get("threadId")?.as_str()?;
        let peer = super::super::thread_message::peer(id)?;
        let mut message = Message {
            id: codex_protocol::ThreadId::from_string(id).ok()?,
            action: "Sending message to",
            label: peer,
            body: inv.arguments.as_ref()?.get("prompt")?.as_str()?.to_owned(),
        };
        match self.success() {
            None => (),
            Some(false) => {
                message.action = "Failed to send message to";
                let error = match self.result.as_ref()? {
                    Err(error) => error.as_str(),
                    Ok(result) => result.content.first()?.text()?,
                };
                message.body = format!("{error}\n\n{}", message.body);
            }
            Some(true) => {
                let result = self.result.as_ref()?.as_ref().ok()?;
                let text;
                let receipt = if let Some(data) = &result.structured_content {
                    data
                } else {
                    text = serde_json::from_str::<Value>(result.content.first()?.text()?).ok()?;
                    &text
                };
                if receipt.get("threadId")?.as_str()? != id {
                    return None;
                }
                if let Some(role @ ("Main chat" | "Side chat" | "External chat")) =
                    receipt.get("targetChat").and_then(Value::as_str)
                {
                    message.label.push_str(&format!(" ({role})"));
                }
                message.action = match receipt.get("queued") {
                    Some(Value::Bool(true)) => "Queued message for",
                    Some(Value::Bool(false)) | None => "Sent message to",
                    _ => return None,
                };
            }
        }
        Some(message)
    }
}

#[cfg(test)]
mod tests {
    use super::super::McpInvocation;
    use super::super::McpToolCallCell;
    use crate::history_cell::HistoryCell;
    use codex_protocol::ThreadId;
    use codex_protocol::mcp::CallToolResult;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn ag_thread_message_requires_a_matching_receipt() {
        let id = ThreadId::new().to_string();
        let make = |server: &str| {
            McpToolCallCell::new(
                "call".into(),
                McpInvocation {
                    server: server.into(),
                    environment_id: None,
                    tool: "send_message_to_thread".into(),
                    arguments: Some(json!({"threadId":id,"prompt":"private input"})),
                },
                false,
            )
        };
        let mut cell = make("codex_threads");
        let peer = super::super::super::thread_message::peer(&id).unwrap();
        assert_eq!(
            cell.tool_call_labels(),
            [format!("Sending message to {peer}")]
        );
        for (target, queued, expected) in [
            (id.clone(), true, format!("Queued message for {peer}")),
            (id.clone(), false, format!("Sent message to {peer}")),
            (
                ThreadId::new().to_string(),
                false,
                "Called codex_threads.send_message_to_thread".to_owned(),
            ),
        ] {
            let receipt = json!({"threadId":target,"queued":queued});
            cell.complete(
                Duration::ZERO,
                Ok(CallToolResult {
                    content: vec![json!({"type":"text","text":receipt.to_string()})],
                    structured_content: None,
                    is_error: Some(false),
                    meta: None,
                }),
            );
            assert_eq!(cell.tool_call_labels(), [expected]);
        }
        cell.complete(Duration::ZERO, Err("failed".into()));
        assert_eq!(
            cell.tool_call_labels(),
            [format!("Failed to send message to {peer}")]
        );
        assert!(!make("unrelated").is_thread_message());
    }
}
