use super::fork::QueuedItemFork;
use super::*;

pub(super) fn queued_input_payload(
    input: &TurnInput,
    metadata: Option<&HashMap<String, String>>,
    client_turn_id: Option<&str>,
    daybreak: Option<&QueuedDaybreak>,
) -> Result<String, QueueServiceError> {
    if metadata.is_none() && client_turn_id.is_none() && daybreak.is_none() {
        return Ok(serde_json::to_string(input)?);
    }
    let mut payload = serde_json::to_value(input)?;
    // Keep TurnInput's wire shape so older readers can still execute the input.
    if let Some(metadata) = metadata {
        payload["UserInput"]["responsesapi_client_metadata"] = serde_json::to_value(metadata)?;
    }
    if let Some(client_turn_id) = client_turn_id {
        payload["UserInput"]["client_turn_id"] = client_turn_id.into();
    }
    if let Some(daybreak) = daybreak {
        payload["UserInput"]["daybreak"] = serde_json::to_value(daybreak)?;
    }
    Ok(serde_json::to_string(&payload)?)
}

impl TryFrom<QueuedUserSubmissionRecord> for QueuedItem {
    type Error = QueueServiceError;

    fn try_from(record: QueuedUserSubmissionRecord) -> Result<Self, Self::Error> {
        let mut payload: serde_json::Value = serde_json::from_str(&record.payload)?;
        let (metadata, client_turn_id, daybreak, fork) = if let Some(input) = payload
            .get_mut("UserInput")
            .and_then(serde_json::Value::as_object_mut)
        {
            (
                input.remove("responsesapi_client_metadata"),
                input.remove("client_turn_id"),
                input
                    .remove("daybreak")
                    .map(serde_json::from_value)
                    .transpose()?,
                fork::QueuedItemFork::default(),
            )
        } else {
            let (fork, daybreak) = extract_delegated_fields(&mut payload)?;
            (None, None, daybreak, fork)
        };
        Ok(QueuedItem {
            id: record.id,
            input: serde_json::from_value(payload)?,
            responsesapi_client_metadata: metadata.map(serde_json::from_value).transpose()?,
            client_turn_id: client_turn_id.map(serde_json::from_value).transpose()?,
            daybreak,
            fork,
        })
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

#[cfg(test)]
mod tests;
