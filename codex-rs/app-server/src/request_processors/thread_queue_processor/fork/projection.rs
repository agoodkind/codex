use super::super::*;
use codex_protocol::items::FunctionCallOutputKind;
use codex_protocol::models::ResponseItem;
use codex_protocol::turn_input::AnnotatedResponseItem;

// [ag] Present queued cross-chat delegations in thread/queue/list without failing deserialization.
pub(in crate::request_processors::thread_queue_processor) fn delegated_queued_submission(
    value: QueuedItem,
) -> Result<QueuedSubmission, JSONRPCErrorError> {
    let TurnInput::AnnotatedResponseItem(AnnotatedResponseItem {
        item: ResponseItem::FunctionCallOutput { output, .. },
        annotations,
    }) = value.input
    else {
        return Err(internal_error(
            "queued submission does not contain user input",
        ));
    };
    if annotations.kind != Some(FunctionCallOutputKind::Delegation) {
        return Err(internal_error(
            "queued submission does not contain user input",
        ));
    }
    let raw_text = output.body.to_text().unwrap_or_default();
    let text = codex_state::delegation_input(&raw_text).unwrap_or(raw_text);
    Ok(QueuedSubmission {
        id: value.id.clone(),
        responsesapi_client_metadata: value.responsesapi_client_metadata,
        input: vec![UserInput::Text {
            text,
            text_elements: Vec::new(),
        }],
        client_user_message_id: value.id,
    })
}
