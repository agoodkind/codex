use super::*;
use crate::history_cell::HistoryRenderMode;
use crate::streaming::controller::StreamController;
use pretty_assertions::assert_eq;

fn reference(id: &str) -> String {
    let payload = json!({"display_automation":{"automation_id":id}});
    format!("\u{e200}genui\u{e202}{payload}\u{e201}")
}

fn reply(id: &str, text: String) -> AppServerThreadItemPayload {
    AppServerThreadItemPayload::AgentMessage {
        id: id.into(),
        text,
        file_environment: None,
        phase: Some(MessagePhase::FinalAnswer),
        memory_citation: None,
        delivery: None,
        questions: None,
        moderation: None,
        intelligent_ui: None,
    }
}

fn result(tool: &str, body: serde_json::Value) -> AppServerThreadItemPayload {
    AppServerThreadItemPayload::McpToolCall {
        environment_id: None,
        id: tool.into(),
        server: "codex_apps".into(),
        tool: tool.into(),
        status: McpToolCallStatus::Completed,
        arguments: json!({}),
        app_context: Some(codex_app_server_protocol::McpToolCallAppContext {
            connector_id: "connector_openai_automations".into(),
            link_id: None,
            resource_uri: None,
            app_name: None,
            action_name: None,
        }),
        mcp_app_resource_uri: None,
        plugin_id: None,
        read_only_hint: None,
        mcp_app_ui: None,
        result: Some(Box::new(McpToolCallResult {
            content: vec![json!({"type":"text","text":"Action completed."})],
            structured_content: Some(json!({
                "meta":null, "content":[], "structuredContent":body, "isError":false
            })),
            meta: None,
        })),
        error: None,
        duration_ms: Some(5),
    }
}

fn monitor() -> serde_json::Value {
    json!({"id":"one","title":"Monitor WebKit EWS","display_schedule":null,
        "schedule":"BEGIN:VEVENT\nDTSTART:20261231T053947Z\nRRULE:FREQ=HOURLY\nEND:VEVENT",
        "schedule_status":"active","prompt":"private instructions"})
}

fn text(cell: &dyn HistoryCell, width: u16) -> String {
    cell.display_lines(width)
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn ag_automation_cards_keep_the_preceding_result_on_replay() {
    let (mut chat, mut rx, _ops) = make_chatwidget_manual(None).await;
    drain_insert_history(&mut rx);
    let items = [
        reply("missing", "\u{e200}genui\u{e202}{\"type\":\"display_automation\",\"automation_id\":\"one\"}\u{e201}".into()),
        result(
            "automations.create",
            json!({"success":true,"automation":monitor()}),
        ),
        reply("created", reference("one")),
        result(
            "automations.peek",
            json!({"automations": [
                monitor(),
                {"id": "two", "title": "Second", "display_schedule": "Monday at 9", "schedule_status": "finished"}
            ]}),
        ),
        result(
            "automations.update",
            json!({
                "success": true,
                "automation": {"id": "one", "title": "New name", "schedule_status": "paused"}
            }),
        ),
        reply(
            "changed",
            format!("{}\n\n{}", reference("one"), reference("two")),
        ),
    ];
    let projected = thread_items_to_transcript_cells(
        chat.thread_id,
        &chat.config.cwd,
        items.clone(),
        RawReasoningVisibility::Hidden,
        None,
    );
    for item in items {
        chat.replay_thread_item(item, "turn".into(), ReplayKind::ThreadSnapshot);
    }
    chat.replay_thread_item(
        reply("another", reference("one")),
        "other".into(),
        ReplayKind::ThreadSnapshot,
    );
    let replayed = take_history_cells(&mut rx);
    assert!(text(replayed.last().unwrap().as_ref(), 80).contains("Automation details unavailable"));
    for cells in [
        projected
            .iter()
            .map(|cell| cell.as_ref())
            .collect::<Vec<_>>(),
        replayed.iter().map(|cell| cell.as_ref()).collect(),
    ] {
        let answers = cells
            .into_iter()
            .filter(|cell| cell.as_any().is::<crate::history_cell::AgentMarkdownCell>())
            .collect::<Vec<_>>();
        assert!(text(answers[0], 80).contains("Automation details unavailable"));
        let first = text(answers[1], 80);
        assert!(
            first.contains("Monitor WebKit EWS") && first.contains("Every hour  Active"),
            "{first}"
        );
        assert!(!first.contains("private") && !first.contains("genui"));
        assert!(
            answers[1].raw_lines()[0]
                .to_string()
                .contains(&reference("one"))
        );
        for line in answers[1].display_lines(20) {
            assert!(line.width() <= 20, "{line}");
        }
        assert_eq!(text(answers[1], 80), first);
        let changed = text(answers[2], 80);
        assert!(
            changed.contains("New name") && changed.contains("Paused"),
            "{changed}"
        );
        assert!(
            changed.contains("Second") && changed.contains("Monday at 9  Finished"),
            "{changed}"
        );
        assert!(!changed.contains("Active"));
    }
}

#[tokio::test]
async fn ag_automation_cards_hide_split_markup_until_complete() {
    let (mut chat, _rx, _ops) = make_chatwidget_manual(None).await;
    chat.turn_lifecycle.last_turn_id = Some("turn".into());
    chat.replay_thread_item(
        result("automations.peek", json!({"automations":[monitor()]})),
        "turn".into(),
        ReplayKind::ThreadSnapshot,
    );
    let source = reference("one");
    for ch in source.chars() {
        chat.on_agent_message_delta(ch.to_string());
        let controller = chat.stream_controller.as_ref().unwrap();
        assert!(controller.current_tail_lines().is_empty());
    }
    let controller = chat.stream_controller.as_mut().unwrap();
    controller.set_width(Some(60));
    let (cell, raw) = controller.finalize();
    assert_eq!(raw.unwrap().trim(), source);
    let output = text(cell.unwrap().as_ref(), 60);
    assert!(output.contains("Every hour  Active"), "{output}");
    assert!(!output.contains("genui"));
}

#[test]
fn ag_automation_cards_preserve_examples_and_other_widgets() {
    let other = "\u{e200}genui\u{e202}{}\u{e201}";
    let source = format!(
        "Before\n\n```text\n{}\n```\n\n{other}\n\nAfter\n",
        reference("one")
    );
    let mut controller = StreamController::new(
        Some(100),
        std::path::Path::new("."),
        HistoryRenderMode::Rich,
    );
    controller.push(&source);
    let output = text(controller.finalize().0.unwrap().as_ref(), 100);
    assert!(
        output.contains("display_automation") && output.contains(other),
        "{output}"
    );
    assert!(output.contains("Before") && output.contains("After"));
}

#[test]
fn ag_automation_cards_keep_reference_links_across_a_card() {
    let source = format!(
        "[Report][ews]\n\n{}\n\n[ews]: https://example.org/report\n",
        reference("one")
    );
    let items = [
        result("automations.peek", json!({"automations": [monitor()]})),
        reply("answer", source),
    ];
    let cells = thread_items_to_transcript_cells(
        None,
        std::path::Path::new("."),
        items,
        RawReasoningVisibility::Hidden,
        None,
    );
    let lines = cells.last().unwrap().display_hyperlink_lines(72);
    let links = lines
        .iter()
        .flat_map(|line| &line.hyperlinks)
        .map(|link| link.destination.as_str())
        .collect::<Vec<_>>();
    // Terminals can show both the label and the URL as links.
    assert!(!links.is_empty());
    assert!(links.iter().all(|url| *url == "https://example.org/report"));
    assert!(
        lines
            .iter()
            .any(|line| line.line.to_string().contains("Monitor WebKit EWS"))
    );
}
