use super::*;
use codex_protocol::models::ContentItem;
use codex_protocol::models::ResponseInputItem;
use pretty_assertions::assert_eq;

fn message(role: &str, text: String) -> ResponseItem {
    let part = if role == "assistant" {
        ContentItem::OutputText {
            text,
            annotations: None,
            logprobs: None,
        }
    } else {
        ContentItem::InputText { text }
    };
    ResponseInputItem::Message {
        role: role.into(),
        content: vec![part],
        phase: None,
    }
    .into()
}

#[test]
fn ag_rename_keeps_recent_requests_and_answers_in_order() {
    let mut items = Vec::new();
    for i in 0..10 {
        items.push(message("user", format!("Request {i}")));
        items.push(message("assistant", format!("Answer {i}")));
    }
    items.push(message("developer", "Environment setup".into()));
    items.push(message(
        "user",
        format!("Check {} the release", "⚙".repeat(4000)),
    ));
    let texts: Vec<_> = recent_messages(items.iter())
        .into_iter()
        .map(|item| {
            let RolloutItem::ResponseItem(item) = item else {
                panic!("expected a message")
            };
            let ResponseItem::Message { content, .. } = item.item else {
                panic!("expected a message")
            };
            content.into_iter().next().unwrap().into_text().unwrap()
        })
        .collect();
    assert_eq!(texts.len(), 10);
    assert_eq!(texts[0], "Request 3");
    assert_eq!(texts[6..9], ["Answer 8", "Request 9", "Answer 9"]);
    assert!(texts[9].starts_with("Check "));
    assert!(texts[9].ends_with(" the release"));
    assert!(texts[9].len() <= 2048);
}
