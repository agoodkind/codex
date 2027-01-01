use super::*;

#[test]
fn ag_legacy_queue_payload_decodes_without_optional_metadata() -> Result<(), QueueServiceError> {
    let input = TurnInput::UserInput {
        content: Vec::new(),
        client_id: None,
    };
    let payload = queued_input_payload(&input, None, None, None)?;
    assert_eq!(payload, serde_json::to_string(&input)?);
    let item = QueuedItem::try_from(QueuedUserSubmissionRecord {
        id: "queued".into(),
        thread_id: ThreadId::new(),
        payload,
    })?;
    assert_eq!(item.input, input);
    assert!(item.responsesapi_client_metadata.is_none());
    assert!(item.client_turn_id.is_none());
    assert!(item.fork.model.is_none());
    Ok(())
}
