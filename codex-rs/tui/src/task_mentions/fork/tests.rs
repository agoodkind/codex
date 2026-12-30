use super::*;
use std::cell::Cell;

#[test]
fn ag_claude_tag_selects_the_session_without_requesting_codex_history() {
    let id = Uuid::now_v7();
    let binding = MentionBinding {
        sigil: '@',
        mention: "willow".into(),
        path: format!("thread://claude-{id}"),
    };
    let mut items = [UserInput::Text {
        text: "@willow send hello".into(),
        text_elements: vec![codex_app_server_protocol::TextElement::new(
            codex_app_server_protocol::ByteRange { start: 0, end: 7 },
            Some("@willow".into()),
        )],
    }];
    assert!(apply_task_references(&mut items, &[binding], None, None).is_empty());
    let UserInput::Text { text, .. } = &items[0] else {
        panic!("Expected a text prompt")
    };
    assert!(text.contains("send_message_to_claude"));
    assert!(text.contains(&format!("[@willow](thread://claude-{id})")));
    assert!(!text.contains("read_thread"));
}

#[tokio::test(start_paused = true)]
async fn ag_chat_mentions_retry_until_readable() {
    let checks = Cell::new(0);
    let warned = Cell::new(false);
    let ready = Cell::new(false);
    let search = wait_until_readable(
        || async {
            checks.set(checks.get() + 1);
            ready.get()
        },
        || warned.set(true),
    );
    tokio::pin!(search);
    assert!(futures::poll!(&mut search).is_pending());
    assert!(warned.get());
    tokio::time::advance(Duration::from_millis(250)).await;
    assert!(futures::poll!(&mut search).is_pending());
    assert_eq!(checks.get(), 2);
    ready.set(true);
    tokio::time::advance(Duration::from_millis(500)).await;
    assert!(futures::poll!(&mut search).is_ready());
}
