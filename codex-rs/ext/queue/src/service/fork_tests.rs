use super::*;
use codex_protocol::models::FunctionCallOutputBody;
use codex_protocol::models::FunctionCallOutputPayload;
use codex_protocol::turn_input::ResponseItemAnnotations;
use pretty_assertions::assert_eq;

fn delegated_input(namespace: &str, name: &str, retain: bool) -> TurnInput {
    TurnInput::AnnotatedResponseItem(AnnotatedResponseItem {
        item: ResponseItem::FunctionCallOutput {
            id: None,
            call_id: None,
            name: Some(name.to_string()),
            namespace: Some(namespace.to_string()),
            output: FunctionCallOutputPayload {
                body: FunctionCallOutputBody::Text(
                    "<codex_delegation>\n  <source_thread_id>t1</source_thread_id>\n  <input>hello</input>\n</codex_delegation>"
                        .to_string(),
                ),
                success: None,
            },
            internal_chat_message_metadata_passthrough: None,
        },
        annotations: ResponseItemAnnotations {
            retain,
            kind: Some(FunctionCallOutputKind::Delegation),
        },
    })
}

#[test]
fn ag_delegated_turn_input_validation_and_payload_roundtrip() -> Result<(), QueueServiceError> {
    let valid = delegated_input("codex_threads", "send_message_to_thread", true);
    assert!(is_delegated_turn_input(&valid));
    assert!(!is_delegated_turn_input(&delegated_input(
        "codex_threads",
        "send_message_to_thread",
        false,
    )));
    assert!(!is_delegated_turn_input(&delegated_input(
        "other_server",
        "send_message_to_thread",
        true,
    )));

    let encoded = delegated_payload(&valid, Some("gpt-5.4"), None)?;
    let record = QueuedUserSubmissionRecord {
        id: "q-1".to_string(),
        thread_id: ThreadId::new(),
        payload: encoded,
    };
    let decoded = QueuedItem::try_from(record)?;
    assert_eq!(decoded.input, valid);
    assert_eq!(decoded.fork.model.as_deref(), Some("gpt-5.4"));
    let request = apply_request_overrides(TurnInputRequest::new(decoded.input), &decoded.fork);
    assert_eq!(
        request.thread_settings.model.as_deref(),
        Some("gpt-5.4")
    );
    Ok(())
}
