use crate::history_cell::ActiveMcpCalls;
use crate::history_cell::ComputerActivityCell;
use crate::history_cell::DynamicToolCallCell;
use crate::history_cell::HistoryCell;
use crate::history_cell::McpInvocation;
use crate::history_cell::McpToolCallCell;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_app_server_protocol::DynamicToolCallOutputContentItem;
use codex_app_server_protocol::DynamicToolCallStatus;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::mcp::CallToolResult;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;

fn call(id: &str) -> McpToolCallCell {
    McpToolCallCell::new(
        id.to_owned(),
        McpInvocation {
            environment_id: None,
            server: "lookup".into(),
            tool: "get_issue".into(),
            arguments: Some(json!({"issue": id})),
        },
        /*animations_enabled*/ false,
    )
}

fn result(content: Vec<Value>, structured_content: Option<Value>) -> CallToolResult {
    CallToolResult {
        content,
        structured_content,
        is_error: None,
        meta: None,
    }
}

fn text(lines: Vec<HyperlinkLine>) -> String {
    lines
        .into_iter()
        .map(|line| line.line.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn output(cell: &dyn HistoryCell, index: usize) -> String {
    let details = cell
        .tool_details(index, /*width*/ 80, /*input*/ false)
        .unwrap();
    assert!(details.input.unwrap().is_empty());
    text(details.output)
}

#[test]
fn ag_tool_details_show_json_once_and_open_input_independently() {
    let mut lookup = call("issue-1");
    let structured = json!({"title": "Visible title"});
    let expected = serde_json::to_string_pretty(&structured).unwrap();
    for content in [
        Vec::new(),
        vec![json!({"type":"text","text": structured.to_string()})],
    ] {
        lookup.complete(
            Duration::ZERO,
            Ok(result(content, Some(structured.clone()))),
        );
        assert_eq!(output(&lookup, 0), expected);
        let open = lookup
            .tool_details(/*index*/ 0, /*width*/ 80, /*input*/ true)
            .unwrap();
        assert_eq!(text(open.output), expected);
        assert!(text(open.input.unwrap()).contains("issue-1"));
    }
}

#[test]
fn ag_mcp_groups_reveal_only_the_requested_call() {
    let pending = ActiveMcpCalls::default();
    pending.start(call("first"));
    pending.start(call("second"));
    pending.update_progress("first", "Looking up the issue".to_owned());
    pending.complete("second", Duration::ZERO, Err("Lookup failed".into()));
    assert_eq!(output(&pending, 0), "Looking up the issue");
    assert_eq!(output(&pending, 1), "Error: Lookup failed");

    let mut group = ComputerActivityCell::default();
    group.start(call("first"));
    let content = vec![
        json!({"type":"resource","resource":{"uri":"file:///notes","text":"Some notes"}}),
        json!({"type":"audio","data":"AA==","mimeType":"audio/wav"}),
        json!({"type":"image","data":"AQ==","mimeType":"image/png"}),
        json!({"type":"resource","resource":{"uri":"file:///screenshot","mimeType":"image/png","blob":"Ag=="}}),
    ];
    group.complete(
        call("second"),
        Duration::ZERO,
        Ok(result(content, Some(json!({"count": 2})))),
    );
    assert!(group.tool_images(0).is_empty());
    let images = group.tool_images(1);
    assert_eq!(
        images.iter().map(AsRef::as_ref).collect::<Vec<&str>>(),
        ["AQ==", "Ag=="]
    );
    let body = output(&group, 1);
    assert!(body.contains("Some notes"));
    assert!(body.contains("audio/wav"));
    assert!(body.contains(r#""count": 2"#));
    assert!(!body.contains("=="));
}

#[test]
fn ag_dynamic_details_show_inline_images_without_fetching_urls() {
    let item = ThreadItemPayload::DynamicToolCall {
        id: "inspect".into(),
        namespace: None,
        tool: "inspect".into(),
        arguments: json!({"file": "secret-input"}),
        status: DynamicToolCallStatus::Completed,
        content_items: Some(vec![
            DynamicToolCallOutputContentItem::InputText {
                text: "Two images".into(),
            },
            DynamicToolCallOutputContentItem::InputImage {
                image_url: "data:image/png;base64,AQ==".into(),
            },
            DynamicToolCallOutputContentItem::InputImage {
                image_url: "https://example.org/image.png".into(),
            },
            DynamicToolCallOutputContentItem::InputAudio {
                audio_url: "data:audio/wav;base64,AA==".into(),
            },
        ]),
        success: Some(true),
        duration_ms: None,
    };
    let cell = DynamicToolCallCell::from_item(item).unwrap();
    let images = cell.tool_images(0);
    assert_eq!(images.len(), 1);
    assert_eq!(&*images[0], "data:image/png;base64,AQ==");
    let body = output(&cell, 0);
    assert!(body.contains("Two images"));
    assert!(body.contains("audio/wav"));
    assert!(!body.contains("secret-input"));
    assert!(!body.contains("base64"));
}
