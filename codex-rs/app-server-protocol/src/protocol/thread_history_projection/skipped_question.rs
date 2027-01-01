use crate::protocol::thread_history::ThreadHistoryItemChange;
use crate::protocol::v2::ThreadItem;
use crate::protocol::v2::ThreadItemPayload;
use crate::protocol::v2::UserInput;
use codex_protocol::ResponseItemId;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::input_text;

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

pub(in crate::protocol) fn skipped_question_change(
    item: &ResponseItem,
) -> Option<ThreadHistoryItemChange> {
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
