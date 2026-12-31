//! [ag] Give the title model recent conversation text without replaying tool results.

use codex_protocol::items::TurnItem;
use codex_protocol::models::ContentItem;
use codex_protocol::models::MessagePhase;
use codex_protocol::models::ResponseInputItem;
use codex_protocol::models::ResponseItem;

const MAX_MESSAGE_BYTES: usize = 2048;
const ELLIPSIS: &str = "\n…\n";

/// Select requests and replies independently and return their excerpts in conversation order.
pub fn recent_messages<'a>(
    items: &mut dyn Iterator<Item = &'a ResponseItem>,
    parse_turn_item: fn(&ResponseItem) -> Option<TurnItem>,
) -> impl Iterator<Item = ResponseItem> {
    let mut requests = 8;
    let mut replies = 2;
    let mut history = Vec::new();
    let messages: Vec<_> = items
        .filter(|item| matches!(item, ResponseItem::Message { .. }))
        .collect();
    for item in messages.into_iter().rev() {
        let ResponseItem::Message {
            role,
            content,
            phase,
            ..
        } = item
        else {
            continue;
        };
        let part = match role.as_str() {
            "user" if requests > 0 => {
                // Core excludes injected context and hook prompts from user messages.
                let Some(TurnItem::UserMessage(user)) = parse_turn_item(item) else {
                    continue;
                };
                let Some(text) = excerpt(user.message()) else {
                    continue;
                };
                requests -= 1;
                ContentItem::InputText { text }
            }
            "assistant" if replies > 0 && *phase != Some(MessagePhase::Commentary) => {
                let answer = content
                    .iter()
                    .filter_map(|part| match part {
                        ContentItem::OutputText { text, .. } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let Some(text) = excerpt(answer) else {
                    continue;
                };
                replies -= 1;
                ContentItem::OutputText {
                    text,
                    annotations: None,
                    logprobs: None,
                }
            }
            _ => continue,
        };
        let message = ResponseItem::from(ResponseInputItem::Message {
            role: role.clone(),
            content: vec![part],
            phase: phase.clone(),
        });
        history.push(message);
        if requests == 0 && replies == 0 {
            break;
        }
    }
    history.into_iter().rev()
}

fn excerpt(mut text: String) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if text.len() > MAX_MESSAGE_BYTES {
        // A pasted log can separate the problem at the beginning from the request at the end.
        let half = (MAX_MESSAGE_BYTES - ELLIPSIS.len()) / 2;
        let start = text.floor_char_boundary(half);
        let end = text.ceil_char_boundary(text.len() - half);
        text.replace_range(start..end, ELLIPSIS);
    }
    Some(text)
}
