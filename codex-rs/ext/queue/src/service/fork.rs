//! [ag] Support queueing retained cross-chat delegations in the thread turn queue.

use super::*;
use codex_protocol::items::FunctionCallOutputKind;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::ThreadSettingsOverrides;
use codex_protocol::turn_input::AnnotatedResponseItem;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct QueuedItemFork {
    pub(super) model: Option<String>,
}

pub(super) fn is_delegated_turn_input(input: &TurnInput) -> bool {
    matches!(
        input,
        TurnInput::AnnotatedResponseItem(AnnotatedResponseItem {
            item: ResponseItem::FunctionCallOutput {
                call_id: None,
                namespace: Some(namespace),
                name: Some(name),
                ..
            },
            annotations,
        }) if annotations.retain
            && annotations.kind == Some(FunctionCallOutputKind::Delegation)
            && namespace == "codex_threads"
            && name == "send_message_to_thread"
    )
}

pub(super) fn apply_request_overrides(
    request: TurnInputRequest,
    fork: &QueuedItemFork,
) -> TurnInputRequest {
    if let Some(model) = fork.model.clone() {
        request.with_thread_settings(ThreadSettingsOverrides {
            model: Some(model),
            ..Default::default()
        })
    } else {
        request
    }
}

pub(super) fn delegated_payload(
    input: &TurnInput,
    model: Option<&str>,
    daybreak: Option<&QueuedDaybreak>,
) -> Result<String, QueueServiceError> {
    if model.is_none() && daybreak.is_none() {
        return Ok(serde_json::to_string(input)?);
    }
    let mut payload = serde_json::to_value(input)?;
    if let Some(object) = payload
        .get_mut("AnnotatedResponseItem")
        .and_then(serde_json::Value::as_object_mut)
    {
        if let Some(model) = model {
            object.insert("model".to_string(), model.into());
        }
        if let Some(daybreak) = daybreak {
            object.insert("daybreak".to_string(), serde_json::to_value(daybreak)?);
        }
    }
    Ok(serde_json::to_string(&payload)?)
}

pub(super) fn extract_delegated_fields(
    payload: &mut serde_json::Value,
) -> Result<(QueuedItemFork, Option<QueuedDaybreak>), QueueServiceError> {
    let Some(object) = payload
        .get_mut("AnnotatedResponseItem")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Ok((QueuedItemFork::default(), None));
    };
    let model = object
        .remove("model")
        .map(serde_json::from_value)
        .transpose()?;
    let daybreak = object
        .remove("daybreak")
        .map(serde_json::from_value)
        .transpose()?;
    Ok((QueuedItemFork { model }, daybreak))
}

impl QueuedItemService {
    /// [ag] Enqueues a retained cross-chat delegation to start when the thread becomes idle.
    pub async fn enqueue_delegated_item(
        &self,
        thread_id: ThreadId,
        input: TurnInput,
        model: Option<String>,
    ) -> Result<QueuedItem, QueueServiceError> {
        if !is_delegated_turn_input(&input) {
            return Err(QueueServiceError::InvalidInput);
        }
        let daybreak = if let Some(manager) = self.thread_manager.upgrade()
            && let Ok(thread) = manager.get_thread(thread_id).await
        {
            QueuedDaybreak::capture(&thread).await?
        } else {
            None
        };
        let payload = delegated_payload(&input, model.as_deref(), daybreak.as_ref())?;
        let item = {
            let _dispatch_guard = self.dispatch_guard(thread_id).await;
            let item = QueuedItem::try_from(self.queue.enqueue(thread_id, payload).await?)?;
            self.emit_changed(thread_id);
            item
        };
        self.wake_if_loaded(thread_id).await;
        Ok(item)
    }
}

#[cfg(test)]
#[path = "fork_tests.rs"]
mod tests;
