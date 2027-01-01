use super::*;

struct SourceModelItem<'a> {
    response_item: &'a ResponseItem,
    checkpoint: Option<&'a CompactedItem>,
    append_start_index: usize,
}

/// Returns the nonempty source suffix that can be safely appended to `history_items`.
///
/// The destination's complete model-visible transcript must be an exact prefix of the
/// source transcript. Rollout metadata does not participate in transcript identity.
pub(super) fn plan_append(
    source_items: &[RolloutItem],
    history_items: &[RolloutItem],
) -> Option<Vec<RolloutItem>> {
    let source = source_model_items(source_items)?;
    let matched = matching_prefix_len(&source, history_items)?;
    let append_start_index = source.get(matched)?.append_start_index;
    let mut suffix = source_items[append_start_index..]
        .iter()
        .filter(|item| !is_import_marker(item))
        .cloned()
        .collect::<Vec<_>>();
    // The saved prefix might predate import checkpoints. Its active window
    // can be larger than the one in a fresh import of the same file.
    if let Some(index) = suffix
        .iter()
        .rposition(|item| matches!(item.event_msg(), Some(EventMsg::TokenCount(_))))
    {
        suffix[index] = token_count_item(history_items.iter().chain(&suffix[..index]));
    }
    Some(suffix)
}

/// Returns whether source and destination contain the same complete model-visible transcript.
///
/// Rollout metadata does not participate in transcript identity. Unsupported history shapes fail
/// closed.
pub(super) fn model_transcripts_match(
    source_items: &[RolloutItem],
    history_items: &[RolloutItem],
) -> bool {
    let Some(source) = source_model_items(source_items) else {
        return false;
    };
    matching_prefix_len(&source, history_items) == Some(source.len())
}

fn source_model_items(items: &[RolloutItem]) -> Option<Vec<SourceModelItem<'_>>> {
    let mut model_items = Vec::<SourceModelItem<'_>>::new();
    let mut append_start_index = None;
    for (index, item) in items.iter().enumerate() {
        match item {
            RolloutItem::SessionMeta(_)
            | RolloutItem::InterAgentCommunicationMetadata { .. }
            | RolloutItem::TokenUsageRecord(_)
            | RolloutItem::RealtimeItem(_) => {}
            RolloutItem::Compacted(checkpoint) => {
                let previous = model_items.last_mut()?;
                if previous.checkpoint.replace(checkpoint).is_some() {
                    return None;
                }
            }
            RolloutItem::ResponseItem(response_item) => {
                model_items.push(SourceModelItem {
                    response_item: &response_item.item,
                    checkpoint: None,
                    append_start_index: append_start_index.take().unwrap_or(index),
                });
            }
            RolloutItem::EventMsg {
                event: EventMsg::TurnStarted(_),
                ..
            } => {
                append_start_index = Some(index);
            }
            RolloutItem::EventMsg {
                event: EventMsg::UserMessage(_),
                ..
            } => {
                append_start_index.get_or_insert(index);
            }
            RolloutItem::EventMsg {
                event: EventMsg::AgentMessage(event),
                ..
            } if event.message != EXTERNAL_SESSION_IMPORTED_MARKER => {
                append_start_index = Some(index);
            }
            RolloutItem::EventMsg {
                event: EventMsg::ContextCompacted(_) | EventMsg::ThreadRolledBack(_),
                ..
            }
            | RolloutItem::InterAgentCommunication(_)
            | RolloutItem::TurnContext(_)
            | RolloutItem::RetainedContext(_)
            | RolloutItem::DynamicToolsUpdated { .. }
            | RolloutItem::SecurityRiskScore(_)
            | RolloutItem::WorldState(_) => return None,
            RolloutItem::EventMsg { .. } => {}
        }
    }
    Some(model_items)
}

/// Old imports saved the same summary message without a checkpoint. Allow
/// that omission, but require any saved checkpoint to match at this exact position.
fn matching_prefix_len(source: &[SourceModelItem<'_>], items: &[RolloutItem]) -> Option<usize> {
    let mut matched = 0;
    let mut expected_checkpoint = None;
    for item in items {
        match item {
            RolloutItem::SessionMeta(_)
            | RolloutItem::InterAgentCommunicationMetadata { .. }
            | RolloutItem::TokenUsageRecord(_)
            | RolloutItem::RealtimeItem(_)
            | RolloutItem::RetainedContext(_)
            | RolloutItem::DynamicToolsUpdated { .. }
            | RolloutItem::SecurityRiskScore(_) => {}
            RolloutItem::ResponseItem(saved) => {
                let expected = source.get(matched)?;
                if *expected.response_item != saved.item {
                    // Older imports have no summary attribution. Compare the exact
                    // plain message only where the source has a verified checkpoint.
                    expected.checkpoint?;
                    let mut legacy = expected.response_item.clone();
                    legacy.clear_content_item_kinds();
                    if legacy != saved.item {
                        return None;
                    }
                }
                expected_checkpoint = expected.checkpoint;
                matched += 1;
            }
            RolloutItem::Compacted(saved) => {
                if expected_checkpoint.take()? != saved.as_ref() {
                    return None;
                }
            }
            RolloutItem::EventMsg {
                event: EventMsg::ContextCompacted(_) | EventMsg::ThreadRolledBack(_),
                ..
            }
            | RolloutItem::InterAgentCommunication(_)
            | RolloutItem::TurnContext(_)
            | RolloutItem::WorldState(_) => return None,
            RolloutItem::EventMsg { .. } => {}
        }
    }
    Some(matched)
}

fn is_import_marker(item: &RolloutItem) -> bool {
    matches!(
        item,
        RolloutItem::EventMsg { event: EventMsg::AgentMessage(event), .. }
            if event.message == EXTERNAL_SESSION_IMPORTED_MARKER
    )
}

#[cfg(test)]
#[path = "../append_tests.rs"]
mod tests;
