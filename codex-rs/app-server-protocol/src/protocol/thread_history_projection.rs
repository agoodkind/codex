//! Stateless projection from canonical paginated rollout records to thread-history changes.
//!
//! Both history formats use the same projection for skipped questions.

use codex_protocol::ResponseItemId;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::input_text;
use codex_protocol::protocol::EventMsg;
use codex_rollout::RolloutItem;
use codex_rollout::RolloutLine;

use crate::protocol::thread_history::ThreadHistoryChangeSet;
use crate::protocol::thread_history::ThreadHistoryItemChange;
use crate::protocol::thread_history::ThreadHistoryTurnMetadata;
use crate::protocol::v2::ThreadItem;
use crate::protocol::v2::ThreadItemPayload;
use crate::protocol::v2::TurnError;
use crate::protocol::v2::TurnStatus;
use crate::protocol::v2::UserInput;

// [ag] A skip updates the original turn without requesting a model response.
// Give only these injections a transcript entry. Other injected items stay private.
const QUESTION_SKIP_PREFIX: &str = "msg_question_skip";

/// Record a skip in model context and in the original turn's transcript.
pub fn skipped_question_item(turn_id: &str, reply: String) -> ResponseItem {
    let mut item: ResponseItem = ResponseInputItem::Message {
        role: "user".into(),
        content: vec![input_text(reply)],
        phase: None,
    }
    .into();
    item.set_id(Some(ResponseItemId::with_suffix(
        QUESTION_SKIP_PREFIX,
        uuid::Uuid::now_v7(),
    )));
    item.set_turn_id_if_missing(turn_id);
    item
}

pub(super) fn skipped_question_change(item: &ResponseItem) -> Option<ThreadHistoryItemChange> {
    let ResponseItem::Message {
        role,
        content,
        id: Some(id),
        ..
    } = item
    else {
        return None;
    };
    if role != "user"
        || !id
            .strip_prefix(QUESTION_SKIP_PREFIX)
            .is_some_and(|suffix| suffix.starts_with('_'))
    {
        return None;
    }
    let [ContentItem::InputText { text }] = content.as_slice() else {
        return None;
    };
    Some(ThreadHistoryItemChange {
        turn_id: item.turn_id()?.into(),
        item: ThreadItem::untimed(ThreadItemPayload::UserMessage {
            id: id.to_string(),
            client_id: None,
            content: vec![UserInput::Text {
                text: text.clone(),
                text_elements: vec![],
            }],
        }),
    })
}

/// Project one durable rollout line without reconstructing earlier history.
///
/// Callers that replay a JSONL suffix should invoke it once per line, in ordinal order, so storage
/// can preserve the first and latest timestamps for repeated item snapshots independently.
pub fn project_rollout_line(line: &RolloutLine) -> ThreadHistoryChangeSet {
    match &line.item {
        RolloutItem::EventMsg {
            event: EventMsg::TurnStarted(event),
            ..
        } => ThreadHistoryChangeSet {
            changed_turns: vec![ThreadHistoryTurnMetadata {
                turn_id: event.turn_id.clone(),
                root_turn_id: event.root_turn_id.clone(),
                client_turn_id: event.client_turn_id.clone(),
                status: TurnStatus::InProgress,
                error: None,
                started_at: event.started_at,
                completed_at: None,
                duration_ms: None,
            }],
            ..Default::default()
        },
        RolloutItem::EventMsg {
            event: EventMsg::TurnComplete(event),
            ..
        } => ThreadHistoryChangeSet {
            changed_turns: vec![ThreadHistoryTurnMetadata {
                turn_id: event.turn_id.clone(),
                root_turn_id: event.root_turn_id.clone(),
                client_turn_id: event.client_turn_id.clone(),
                status: if event.error.is_some() {
                    TurnStatus::Failed
                } else {
                    TurnStatus::Completed
                },
                error: event.error.clone().map(TurnError::from),
                started_at: event.started_at,
                completed_at: event.completed_at,
                duration_ms: event.duration_ms,
            }],
            ..Default::default()
        },
        RolloutItem::EventMsg {
            event: EventMsg::TurnAborted(event),
            ..
        } => {
            let Some(turn_id) = event.turn_id.as_ref() else {
                return ThreadHistoryChangeSet::default();
            };
            ThreadHistoryChangeSet {
                changed_turns: vec![ThreadHistoryTurnMetadata {
                    turn_id: turn_id.clone(),
                    root_turn_id: event.root_turn_id.clone(),
                    client_turn_id: event.client_turn_id.clone(),
                    status: TurnStatus::Interrupted,
                    error: event.error.clone().map(TurnError::from),
                    started_at: event.started_at,
                    completed_at: event.completed_at,
                    duration_ms: event.duration_ms,
                }],
                ..Default::default()
            }
        }
        RolloutItem::EventMsg {
            event: EventMsg::ItemCompleted(event),
            ..
        } => ThreadHistoryChangeSet {
            changed_items: vec![ThreadHistoryItemChange {
                turn_id: event.turn_id.clone(),
                item: ThreadItem::from(event),
            }],
            ..Default::default()
        },
        RolloutItem::ResponseItem(item) => ThreadHistoryChangeSet {
            changed_items: skipped_question_change(&item.item).into_iter().collect(),
            ..Default::default()
        },
        RolloutItem::DynamicToolsUpdated { .. }
        | RolloutItem::SessionMeta(_)
        | RolloutItem::InterAgentCommunication(_)
        | RolloutItem::InterAgentCommunicationMetadata { .. }
        | RolloutItem::Compacted(_)
        | RolloutItem::TurnContext(_)
        | RolloutItem::TokenUsageRecord(_)
        | RolloutItem::WorldState(_)
        | RolloutItem::RealtimeItem(_)
        | RolloutItem::RetainedContext(_)
        | RolloutItem::SecurityRiskScore(_)
        | RolloutItem::EventMsg { .. } => ThreadHistoryChangeSet::default(),
    }
}

#[cfg(test)]
#[path = "thread_history_projection_tests.rs"]
mod tests;
