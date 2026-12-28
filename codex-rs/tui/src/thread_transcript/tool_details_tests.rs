use super::*;
use crate::terminal_hyperlinks::HyperlinkLine;
use crate::test_support::PathBufExt;
use crate::test_support::test_path_buf;
use crate::thread_transcript::RawReasoningVisibility;
use crate::thread_transcript::thread_items_to_transcript_cells;
use codex_app_server_protocol::CollabAgentState;
use codex_app_server_protocol::CollabAgentStatus;
use codex_app_server_protocol::WebSearchAction;
use codex_app_server_protocol::WebSearchItem;
use serde_json::json;

fn text(lines: &[HyperlinkLine]) -> String {
    lines
        .iter()
        .map(|line| line.line.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn ag_replay_keeps_web_results_agent_replies_and_image_errors_separate_from_input() {
    let agent_id = "00000000-0000-0000-0000-000000000002";
    let reply = format!("{}\nlast line", "a".repeat(300));
    let items = [
        ThreadItemPayload::WebSearch(WebSearchItem {
            id: "web".into(),
            action: Some(WebSearchAction::FindInPage {
                url: Some("https://example.com".into()),
                pattern: Some("pattern".into()),
            }),
            query: String::new(),
            results: Some(vec![json!({"match": "result text"})]),
        }),
        ThreadItemPayload::CollabAgentToolCall {
            id: "wait".into(),
            tool: CollabAgentTool::Wait,
            status: CollabAgentToolCallStatus::Completed,
            sender_thread_id: "00000000-0000-0000-0000-000000000001".into(),
            receiver_thread_ids: vec![agent_id.into()],
            prompt: Some("Inspect the parser".into()),
            model: None,
            reasoning_effort: None,
            agents_states: [(
                agent_id.into(),
                CollabAgentState {
                    status: CollabAgentStatus::Completed,
                    message: Some(reply),
                },
            )]
            .into(),
        },
        ThreadItemPayload::ImageGeneration(
            serde_json::from_value(json!({
                "id": "image",
                "status": "failed",
                "result": "",
                "revisedPrompt": "Draw a diagram",
                "failure": {"type": "usageLimitExceeded", "limitId": "image-limit"}
            }))
            .unwrap(),
        ),
    ];
    let cells = thread_items_to_transcript_cells(
        /*thread_id*/ None,
        &test_path_buf("/workspace").abs(),
        items,
        RawReasoningVisibility::Hidden,
        /*config*/ None,
    );
    for (cell, (result, argument)) in cells.iter().zip([
        ("result text", "pattern"),
        ("last line", "Inspect the parser"),
        ("image-limit", "Draw a diagram"),
    ]) {
        let closed = cell
            .tool_details(/*index*/ 0, /*width*/ 80, /*input*/ false)
            .unwrap();
        assert!(text(&closed.output).contains(result));
        assert!(!text(&closed.output).contains(argument));
        assert!(closed.input.unwrap().is_empty());
        let opened = cell
            .tool_details(/*index*/ 0, /*width*/ 80, /*input*/ true)
            .unwrap();
        assert!(text(&opened.input.unwrap()).contains(argument));
    }
    assert_eq!(cells.len(), 3);
}
