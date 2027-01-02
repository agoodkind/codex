use super::*;
use codex_app_server_protocol::FunctionCallOutputKind;
use codex_protocol::models::FunctionCallOutputBody;

#[tokio::test]
async fn ag_thread_message_appears_before_completion_once_in_order() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(None).await;
    chat.show_welcome_banner = false;
    let _ = drain_insert_history(&mut rx);
    let mut items = Vec::new();
    for (key, label) in [("one", "Side chat"), ("two", "External chat")] {
        let sender = codex_protocol::ThreadId::new();
        let item = AppServerThreadItemPayload::FunctionCallOutput {
            id: key.into(),
            is_steer: true,
            namespace: Some("codex_threads".into()),
            name: "send_message_to_thread".into(),
            kind: Some(FunctionCallOutputKind::Delegation),
            output: FunctionCallOutputBody::Text(format!(
                "<codex_delegation>\n  <source_thread_id>{sender}</source_thread_id>\n  <source_chat>{label}</source_chat>\n  <input>Message {key}</input>\n</codex_delegation>"
            )),
        };
        chat.handle_server_notification(
            ServerNotification::ItemStarted(ItemStartedNotification::new(
                "thread".into(),
                "turn".into(),
                item.clone(),
                0,
            )),
            None,
        );
        items.push(item);
    }
    let rows: Vec<_> = drain_insert_history(&mut rx)
        .into_iter()
        .map(|lines| {
            lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0].contains("(Side chat)") && !rows[0].contains("Message one"),
        "{rows:?}"
    );
    assert!(
        rows[1].contains("(External chat)") && !rows[1].contains("Message two"),
        "{rows:?}"
    );
    for item in items {
        chat.handle_server_notification(
            ServerNotification::ItemCompleted(ItemCompletedNotification::new(
                "thread".into(),
                "turn".into(),
                item,
                Some(0),
                1,
            )),
            None,
        );
    }
    assert!(drain_insert_history(&mut rx).is_empty());
}
