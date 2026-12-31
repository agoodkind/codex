//! [ag] Match recoverable requests and interpret the operator's reply.

use crate::DELEGATION_TOOLS;
use crate::NAMESPACE;
use codex_app_server_protocol::McpServerElicitationAction;
use codex_app_server_protocol::McpServerElicitationRequest;
use codex_app_server_protocol::McpServerElicitationRequestParams;
use codex_app_server_protocol::McpServerElicitationRequestResponse;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;

const MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX: &str = "mcp_tool_call_approval_";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct PendingChatToolApproval {
    pub thread_id: ThreadId,
    pub turn_id: Option<String>,
    pub call_id: String,
    pub tool_name: String,
    pub arguments: Value,
    pub elicitation: McpServerElicitationRequestParams,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestoredApprovalDecision {
    Approved,
    Declined,
    Cancelled,
}

pub fn extract_call_id(rmcp_request_id: &codex_protocol::mcp::RequestId) -> String {
    match rmcp_request_id {
        codex_protocol::mcp::RequestId::String(id) => id
            .strip_prefix(MCP_TOOL_APPROVAL_QUESTION_ID_PREFIX)
            .unwrap_or(id)
            .to_string(),
        codex_protocol::mcp::RequestId::Integer(id) => id.to_string(),
    }
}

pub fn approval_from_elicitation(
    thread_id: ThreadId,
    call_id: String,
    params: &McpServerElicitationRequestParams,
) -> Option<PendingChatToolApproval> {
    if params.server_name != NAMESPACE {
        return None;
    }
    let McpServerElicitationRequest::Form {
        meta: Some(meta), ..
    } = &params.request
    else {
        return None;
    };
    if meta.get("codex_approval_kind").and_then(Value::as_str) != Some("mcp_tool_call") {
        return None;
    }
    let tool_name = meta.get("tool_name").and_then(Value::as_str)?;
    if !DELEGATION_TOOLS.contains(&tool_name) {
        return None;
    }
    let arguments = meta
        .get("tool_params")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    Some(PendingChatToolApproval {
        thread_id,
        turn_id: params.turn_id.clone(),
        call_id,
        tool_name: tool_name.to_string(),
        arguments,
        elicitation: params.clone(),
    })
}

fn rejects(answer: &str) -> bool {
    let lower = answer.to_ascii_lowercase();
    lower.contains("cancel") || lower.contains("decline") || lower == "no"
}

pub fn parse_restored_approval_decision(
    response: Option<McpServerElicitationRequestResponse>,
) -> RestoredApprovalDecision {
    let Some(response) = response else {
        return RestoredApprovalDecision::Cancelled;
    };
    match response.action {
        McpServerElicitationAction::Accept => {
            if let Some(content) = response.content.as_ref().and_then(Value::as_object) {
                let has_explicit_rejection = content.values().any(|value| match value {
                    Value::String(answer) => rejects(answer),
                    Value::Array(items) => items.iter().filter_map(Value::as_str).any(rejects),
                    _ => false,
                });
                if has_explicit_rejection {
                    return RestoredApprovalDecision::Declined;
                }
            }
            RestoredApprovalDecision::Approved
        }
        McpServerElicitationAction::Decline => RestoredApprovalDecision::Declined,
        McpServerElicitationAction::Cancel => RestoredApprovalDecision::Cancelled,
    }
}
