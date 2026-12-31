//! [ag] Record observations for the next turn without copying tool inputs or approvals.

use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::ThreadItemPayload;
use serde_json::Value;
use serde_json::json;

pub const MAX_OPERATIONS: usize = 24;
const EXCERPT_BYTES: usize = 512;

pub fn excerpt(value: &str) -> String {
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

pub fn pending_request(request: &ServerRequest) -> Value {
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

pub fn observed(item: &ThreadItemPayload) -> Option<Value> {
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
