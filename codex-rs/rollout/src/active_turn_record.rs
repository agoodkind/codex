//! [ag] Include private recovery metadata in the normal turn-start write.
//! Turn IDs alone never authorize recovery. The server checks ownership and permissions.

use crate::RolloutItem;
use crate::rollout_file_name::RolloutFileName;
use codex_protocol::protocol::EventMsg;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::io;
use std::io::Read;
use std::io::Seek;
use std::path::Path;
use std::sync::Arc;

tokio::task_local! {
    static RECORD: Arc<Value>;
}

pub(crate) type Record = (String, Arc<Value>);

/// Only the task that publishes the original turn can attach this private metadata.
pub async fn with_record(value: Value, publish: impl Future<Output = ()>) {
    RECORD.scope(Arc::new(value), publish).await;
}

pub(crate) fn start_id(item: &RolloutItem) -> Option<&str> {
    match item.event_msg()? {
        EventMsg::TurnStarted(event) => Some(&event.turn_id),
        _ => None,
    }
}

pub(crate) fn capture(items: &[RolloutItem]) -> Option<Record> {
    let value = RECORD.try_with(Arc::clone).ok()?;
    let id = value.get("turn_id")?.as_str()?;
    if !items.iter().any(|item| start_id(item) == Some(id)) {
        return None;
    }
    Some((id.to_owned(), value))
}

#[derive(Deserialize)]
struct Line {
    #[serde(rename = "type")]
    kind: String,
    payload: Payload,
    daemon_recovery: Option<Value>,
    metadata: Option<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    sender_user_messages: Option<Delivery>,
}

#[derive(Deserialize)]
struct Delivery {
    receiver_turn_id: String,
    receiver_message_id: String,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(rename = "type")]
    kind: Option<String>,
    role: Option<String>,
    id: Option<String>,
    name: Option<String>,
    namespace: Option<String>,
    call_id: Option<String>,
    turn_id: Option<String>,
    internal_chat_message_metadata_passthrough: Option<Attribution>,
    turn_attribution: Option<Attribution>,
}

impl Payload {
    // Only the host attaches sender evidence when it admits a task message.
    fn delivery_turn(&self, metadata: Option<Metadata>) -> Option<String> {
        let delivery = metadata?.sender_user_messages?;
        let turn = self
            .internal_chat_message_metadata_passthrough
            .as_ref()?
            .turn_id
            .as_ref()?;
        if self.call_id.is_some()
            || delivery.receiver_message_id.is_empty()
            || self.id.as_ref() != Some(&delivery.receiver_message_id)
            || turn != &delivery.receiver_turn_id
        {
            return None;
        }
        match (self.namespace.as_deref()?, self.name.as_deref()?) {
            ("codex_app" | "codex_tui" | "codex_threads", "send_message_to_thread")
            | ("codex_app" | "codex_threads", "create_thread")
            | ("cloud_threads", "send_message") => Some(delivery.receiver_turn_id),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct Attribution {
    turn_id: Option<String>,
    turn_trigger: Option<String>,
}

/// Search only the newest turn, including its persisted input and execution context.
pub async fn latest(path: &Path) -> io::Result<Option<Value>> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let Some(name) = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(RolloutFileName::parse)
        else {
            return Ok(None);
        };
        let reader = crate::open_rollout_seekable_reader(&path, || false)?;
        scan(reader, &name.thread_id().to_string())
    })
    .await
    .map_err(io::Error::other)?
}

fn scan(reader: impl Read + Seek, thread_id: &str) -> io::Result<Option<Value>> {
    let mut scanner = crate::ReverseJsonlScanner::new(reader)?;
    let mut context = None;
    let mut input = None;
    let mut saw_user = false;
    let mut closed = HashSet::new();
    let mut latest: Option<Value> = None;
    while let Some(crate::reverse_jsonl_scanner::ScanOutcome::Parsed(line)) =
        scanner.scan_next::<Line>()?
    {
        let payload = line.payload;
        match (line.kind.as_str(), payload.kind.as_deref()) {
            ("turn_context", _) => context = payload.turn_id,
            ("response_item", Some("message")) if payload.role.as_deref() == Some("user") => {
                saw_user = true;
                if let Some(id) = payload
                    .internal_chat_message_metadata_passthrough
                    .and_then(|m| m.turn_id)
                {
                    input = Some(id);
                }
            }
            ("response_item", Some("function_call_output")) => {
                if let Some(id) = payload.delivery_turn(line.metadata) {
                    input = Some(id);
                }
            }
            ("event_msg", Some("turn_aborted" | "task_complete")) => {
                let Some(id) = payload.turn_id else {
                    return Ok(None);
                };
                closed.insert(id);
            }
            ("event_msg", Some("task_started")) => {
                let Some(id) = payload.turn_id else {
                    return Ok(None);
                };
                let recovery = payload
                    .turn_attribution
                    .and_then(|a| a.turn_trigger)
                    .as_deref()
                    == Some("daemon_recovery");
                if closed.contains(&id) {
                    return Ok(None);
                }
                // A live transfer starts sampling again under the original turn ID.
                // Keep the latest writer but allow its input to predate the transfer.
                let Some(record) = latest.take().or(line.daemon_recovery) else {
                    return Ok(None);
                };
                if record["thread_id"] != thread_id || record["turn_id"] != id {
                    return Ok(None);
                }
                if context.as_ref() == Some(&id)
                    && (input.as_ref() == Some(&id) || (recovery && saw_user))
                {
                    return Ok(Some(record));
                }
                latest = Some(record);
            }
            _ => {}
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
