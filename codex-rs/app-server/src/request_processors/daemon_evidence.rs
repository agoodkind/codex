//! [ag] Record observations for the next turn without copying tool inputs or approvals.

use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::Turn;
use codex_core::CodexThread;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::plaintext_agent_message_content;
use serde_json::Value;
use serde_json::json;

pub(crate) const MAX_OPERATIONS: usize = 24;
pub(super) const MAX_CHILDREN: usize = 16;
const EXCERPT_BYTES: usize = 512;

pub(crate) fn excerpt(value: &str) -> String {
    // Avoid retaining partial credentials at the truncation boundary.
    let text = value.trim();
    let lower = text[..text.floor_char_boundary(2 * EXCERPT_BYTES)].to_ascii_lowercase();
    if [
        "password",
        "secret",
        "authorization",
        "cookie",
        "token",
        "api_key",
        "api-key",
        "private key",
        "bearer ",
        "://",
    ]
    .iter()
    .any(|word| lower.contains(word))
    {
        return "[redacted]".into();
    }
    let mut safe = codex_secrets::redact_secrets(
        text[..text.floor_char_boundary(2 * EXCERPT_BYTES)].to_owned(),
    );
    safe.retain(|ch| !ch.is_control() || ch == '\n');
    if safe.len() > EXCERPT_BYTES {
        safe.truncate(safe.floor_char_boundary(EXCERPT_BYTES));
        safe.push('…');
    }
    safe
}

pub(super) async fn objective(child: &CodexThread) -> Option<String> {
    let history = child.conversation_history_snapshot().await;
    let mut last = None;
    for item in history.items() {
        match item {
            ResponseItem::AgentMessage { content, .. } => {
                if let Some(message) = plaintext_agent_message_content(content) {
                    last = Some(excerpt(&message));
                }
            }
            ResponseItem::Message { role, content, .. } if role == "user" => {
                if let Some(ContentItem::InputText { text }) = content.last()
                    && !text.starts_with('<')
                {
                    last = Some(excerpt(text));
                }
            }
            _ => {}
        }
    }
    last
}

fn pending_request(request: &ServerRequest) -> Value {
    let kind = match request {
        ServerRequest::CommandExecutionRequestApproval { .. }
        | ServerRequest::ExecCommandApproval { .. } => "command approval",
        ServerRequest::FileChangeRequestApproval { .. }
        | ServerRequest::ApplyPatchApproval { .. } => "file approval",
        ServerRequest::ToolRequestUserInput { .. } => "unanswered question",
        ServerRequest::PermissionsRequestApproval { .. } => "permission approval",
        ServerRequest::McpServerElicitationRequest { .. } => "MCP input",
        ServerRequest::DynamicToolCall { .. } => "client tool",
        ServerRequest::ChatgptAuthTokensRefresh { .. }
        | ServerRequest::AttestationGenerate { .. } => "authentication",
    };
    json!({"request_id": request.id(), "pending": kind})
}

fn observed(item: &ThreadItemPayload) -> Option<Value> {
    let id = excerpt(item.id());
    Some(match item {
        ThreadItemPayload::CommandExecution {
            command,
            cwd,
            process_id,
            status,
            aggregated_output,
            exit_code,
            ..
        } => json!({
            "id": id, "command": excerpt(command), "cwd": cwd, "terminal": process_id,
            "status": status, "exit_code": exit_code, "output": aggregated_output.as_deref().map(excerpt)
        }),
        ThreadItemPayload::McpToolCall {
            server,
            tool,
            status,
            ..
        } => json!({
            "id": id, "server": excerpt(server), "tool": excerpt(tool), "status": status
        }),
        ThreadItemPayload::DynamicToolCall { tool, status, .. } => json!({
            "id": id, "tool": excerpt(tool), "status": status
        }),
        ThreadItemPayload::CollabAgentToolCall { tool, status, .. } => json!({
            "id": id, "tool": tool, "status": status
        }),
        ThreadItemPayload::FileChange { status, .. } => json!({
            "id": id, "tool": "file change", "status": status
        }),
        ThreadItemPayload::FunctionCallOutput { name, .. } => json!({
            "id": id, "tool": excerpt(name), "status": "output recorded"
        }),
        ThreadItemPayload::AgentMessage { text, .. } if !text.is_empty() => json!({
            "id": id, "assistant_text": excerpt(text)
        }),
        _ => return None,
    })
}

pub(super) async fn operations(
    thread: &CodexThread,
    turn: Option<&Turn>,
    requests: &[ServerRequest],
) -> Vec<Value> {
    let mut evidence: Vec<_> = requests
        .iter()
        .take(MAX_OPERATIONS)
        .map(pending_request)
        .collect();
    for terminal in thread
        .list_background_terminals()
        .await
        .into_iter()
        .take(MAX_OPERATIONS)
    {
        evidence.push(json!({
            "id": excerpt(&terminal.item_id), "command": excerpt(&terminal.command),
            "cwd": terminal.cwd, "terminal": terminal.process_id, "status": "running at snapshot"
        }));
    }
    if let Some(turn) = turn {
        evidence.extend(
            turn.item_payloads()
                .rev()
                .filter_map(observed)
                .take(MAX_OPERATIONS),
        );
    }
    evidence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_command_evidence_limits_output_and_excludes_credentials() {
        let item: ThreadItemPayload = serde_json::from_value(json!({
            "type":"commandExecution","id":"command-1","command":"curl -H 'Authorization: private'",
            "cwd":"/work","status":"inProgress","processId":"128",
            "commandActions":[],"aggregatedOutput":"é".repeat(1024)
        }))
        .expect("command");
        let evidence = observed(&item).expect("command evidence");
        assert_eq!(evidence["id"], "command-1");
        assert_eq!(evidence["command"], "[redacted]");
        assert_eq!(evidence["terminal"], "128");
        assert_eq!(evidence["output"], format!("{}…", "é".repeat(256)));
    }
}
