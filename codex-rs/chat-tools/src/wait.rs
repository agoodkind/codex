//! [ag] Compare the newest turn and item with a wait cursor and report the first reason to wake.

use codex_app_server_protocol::Thread;
use codex_app_server_protocol::ThreadItemEntry;
use codex_app_server_protocol::ThreadItemPayload;
use codex_app_server_protocol::ThreadStatus;
use codex_app_server_protocol::Turn;
use codex_app_server_protocol::TurnStatus;
use serde_json::Value;
use serde_json::json;

pub fn result(
    timed_out: bool,
    wake: Option<Value>,
    polls: Vec<Value>,
    errors: Vec<Value>,
) -> Value {
    let mut result = json!({"timedOut": timed_out, "wake": wake, "polls": polls});
    if !errors.is_empty() {
        result["errors"] = json!(errors);
    }
    result
}

pub(crate) fn wake_reason(
    thread_id: &str,
    status: &ThreadStatus,
    latest: Option<&Turn>,
    changed: bool,
) -> Option<Value> {
    match (status, latest) {
        (ThreadStatus::Idle, Some(turn)) if changed && turn.status != TurnStatus::InProgress => {
            Some(json!({
                "threadId": thread_id,
                "reason": "turnCompleted",
                "turnId": turn.id
            }))
        }
        (ThreadStatus::Idle, Some(_)) => None,
        (ThreadStatus::Idle, None) | (ThreadStatus::NotLoaded | ThreadStatus::SystemError, _) => {
            Some(json!({
                "threadId": thread_id,
                "reason": "inactiveStatus"
            }))
        }
        (ThreadStatus::Active { active_flags }, _) if !active_flags.is_empty() => Some(json!({
            "threadId": thread_id,
            "reason": "actionableStatus"
        })),
        (ThreadStatus::Active { .. }, _) => None,
    }
}

fn latest_tool_marker(turn: &Turn, items: &[ThreadItemEntry]) -> Option<Value> {
    items.iter().find_map(|entry| match &entry.item.payload {
        ThreadItemPayload::CommandExecution { id, status, .. } => Some(json!({
            "id": id,
            "turnId": turn.id,
            "type": "commandExecution",
            "name": "commandExecution",
            "status": status
        })),
        ThreadItemPayload::FileChange { id, status, .. } => Some(json!({
            "id": id,
            "turnId": turn.id,
            "type": "fileChange",
            "name": "fileChange",
            "status": status
        })),
        ThreadItemPayload::ImageGeneration(item) => Some(json!({
            "id": item.id,
            "turnId": turn.id,
            "type": "imageGeneration",
            "name": "imageGeneration",
            "status": item.status
        })),
        ThreadItemPayload::McpToolCall {
            id, tool, status, ..
        } => Some(json!({
            "id": id,
            "turnId": turn.id,
            "type": "mcpToolCall",
            "name": tool,
            "status": status
        })),
        ThreadItemPayload::DynamicToolCall {
            id, tool, status, ..
        } => Some(json!({
            "id": id,
            "turnId": turn.id,
            "type": "dynamicToolCall",
            "name": tool,
            "status": status
        })),
        ThreadItemPayload::CollabAgentToolCall {
            id, tool, status, ..
        } => Some(json!({
            "id": id,
            "turnId": turn.id,
            "type": "collabAgentToolCall",
            "name": tool,
            "status": status
        })),
        ThreadItemPayload::Sleep(item) => Some(json!({
            "id": item.id,
            "turnId": turn.id,
            "type": "sleep",
            "name": "sleep",
            "status": null
        })),
        ThreadItemPayload::WebSearch(item) => Some(json!({
            "id": item.id,
            "turnId": turn.id,
            "type": "webSearch",
            "name": "webSearch",
            "status": null
        })),
        ThreadItemPayload::UserMessage { .. }
        | ThreadItemPayload::FunctionCallOutput { .. }
        | ThreadItemPayload::HookPrompt { .. }
        | ThreadItemPayload::AgentMessage { .. }
        | ThreadItemPayload::Plan { .. }
        | ThreadItemPayload::Reasoning { .. }
        | ThreadItemPayload::SubAgentActivity { .. }
        | ThreadItemPayload::ImageView { .. }
        | ThreadItemPayload::EnteredReviewMode { .. }
        | ThreadItemPayload::ExitedReviewMode { .. }
        | ThreadItemPayload::ContextCompaction { .. } => None,
    })
}

pub fn poll(
    thread: &Thread,
    latest_turn: Option<&Turn>,
    latest_items: Option<&[ThreadItemEntry]>,
    after_cursor: Option<&str>,
) -> Result<(Value, Option<Value>), String> {
    let cursor = serde_json::to_string(&json!({
        "updatedAt": thread.updated_at,
        "status": thread.status,
        "turnId": latest_turn.map(|turn| &turn.id),
        "turnStatus": latest_turn.map(|turn| &turn.status),
        "latestItemId": latest_items
            .and_then(|items| items.first())
            .map(|entry| entry.item.id())
    }))
    .map_err(|error| error.to_string())?;
    let changed = after_cursor != Some(cursor.as_str());
    let wake = wake_reason(&thread.id, &thread.status, latest_turn, changed);
    let latest_assistant_message = latest_turn.and_then(|turn| {
        turn.item_payloads().rev().find_map(|item| match item {
            ThreadItemPayload::AgentMessage {
                id, text, phase, ..
            } => Some(json!({
                "id": id,
                "turnId": turn.id,
                "phase": phase,
                "text": text
            })),
            _ => None,
        })
    });
    let latest_tool_marker = latest_turn
        .zip(latest_items)
        .and_then(|(turn, items)| latest_tool_marker(turn, items));
    let poll = json!({
        "schemaVersion": 1,
        "thread": {"id": thread.id, "status": thread.status},
        "cursor": cursor,
        "revision": thread.updated_at,
        "changed": changed,
        "latestTurn": latest_turn.map(|turn| json!({
            "id": turn.id,
            "status": turn.status,
            "error": turn.error.as_ref().map(|error| json!({"message": error.message})),
            "startedAt": turn.started_at,
            "completedAt": turn.completed_at,
            "durationMs": turn.duration_ms
        })),
        "latestAssistantMessageId": latest_assistant_message.as_ref().map(|message| &message["id"]),
        "latestAssistantMessage": if changed {
            latest_assistant_message
        } else {
            None
        },
        "latestToolMarkerId": latest_tool_marker.as_ref().map(|marker| &marker["id"]),
        "latestToolMarker": if changed { latest_tool_marker } else { None }
    });
    Ok((poll, wake))
}
