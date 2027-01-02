use super::*;
use crate::history_cell::ComputerActivityCell;
use crate::history_cell::McpInvocation;
use crate::history_cell::McpToolCallCell;
use codex_protocol::mcp::CallToolResult;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;

fn call(id: &str) -> McpToolCallCell {
    McpToolCallCell::new(
        id.into(),
        McpInvocation {
            server: "tack".into(),
            tool: "tack_get_issue".into(),
            environment_id: None,
            arguments: Some(json!({"query":id})),
        },
        false,
    )
}

fn result(title: &str) -> CallToolResult {
    CallToolResult {
        content: vec![],
        structured_content: Some(json!({"title":title})),
        is_error: None,
        meta: None,
    }
}

#[test]
fn ag_thread_message_disclosures_keep_each_body_and_sender_separate() {
    use codex_app_server_protocol::FunctionCallOutputKind;
    use codex_app_server_protocol::ThreadItemPayload;
    use codex_protocol::models::FunctionCallOutputBody;
    let id = codex_protocol::ThreadId::new().to_string();
    let inbound = |key: &str, body: &str| {
        let item = ThreadItemPayload::FunctionCallOutput {
            id: key.into(),
            is_steer: false,
            namespace: Some("codex_threads".into()),
            name: "send_message_to_thread".into(),
            kind: Some(FunctionCallOutputKind::Delegation),
            output: FunctionCallOutputBody::Text(format!(
                "<codex_delegation>\n  <source_thread_id>{id}</source_thread_id>\n  <input>{body}</input>\n</codex_delegation>"
            )),
        };
        Arc::new(crate::history_cell::DeliveredPromptCell::from_tool_output(&item).unwrap())
    };
    let mut sent = McpToolCallCell::new(
        "send".into(),
        McpInvocation {
            server: "codex_threads".into(),
            environment_id: None,
            tool: "send_message_to_thread".into(),
            arguments: Some(json!({"threadId":id,"prompt":"private outgoing"})),
        },
        false,
    );
    let mut live = TranscriptView::default();
    let sending = parked_screen(&mut live, &[], Some(&sent));
    assert!(sending.contains("Sending message to"), "{sending}");
    assert!(!sending.contains("private outgoing"), "{sending}");
    sent.complete(
        Duration::ZERO,
        Ok(CallToolResult {
            content: vec![],
            structured_content: Some(json!({"threadId":id,"targetChat":"Main chat"})),
            is_error: None,
            meta: None,
        }),
    );
    let cells: Vec<Arc<dyn HistoryCell>> = vec![
        Arc::new(call("other")),
        Arc::new(sent),
        inbound(
            "one",
            "**First reply**\n\nThis paragraph wraps in a narrow terminal.",
        ),
        inbound("two", "**Second reply**"),
    ];
    let mut view = TranscriptView::default();
    let narrow = parked_screen(&mut view, &cells, None);
    assert!(
        !narrow.contains("reply") && !narrow.contains("private outgoing"),
        "{narrow}"
    );
    for width in [40, 100] {
        let buffer = render(&mut view, &cells, width, 22);
        let closed = text(&buffer);

        assert_eq!(
            closed.matches("▸ Received message from").count(),
            2,
            "{closed}"
        );
        assert!(
            !closed.contains("reply") && !closed.contains("private outgoing"),
            "{closed}"
        );
        for label in ["▸ Sent message to", "▸ Received message from"] {
            let (row, line) = closed
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains(label))
                .unwrap();
            let column = line[..line.find(label).unwrap()].chars().count() as u16;
            for offset in [0, 2] {
                assert!(
                    buffer[(column + offset, row as u16)]
                        .modifier
                        .contains(ratatui::style::Modifier::DIM)
                );
            }
        }
    }
    let closed = turn_screen(&mut view, &cells);
    assert!(closed.contains("(Main chat)"), "{closed}");
    for (label, visible, hidden) in [
        ("Sent message to", "private outgoing", "First reply"),
        ("Received message from", "First reply", "private outgoing"),
    ] {
        let row = closed
            .lines()
            .position(|line| line.contains(label))
            .unwrap() as u16;
        assert!(view.toggle_disclosure_at(&cells, 4, row));
        let opened = turn_screen(&mut view, &cells);
        assert!(opened.contains(visible), "{opened}");
        assert!(
            !opened.contains(hidden) && !opened.contains("Second reply"),
            "{opened}"
        );
        assert!(!opened.contains("**First reply**"), "{opened}");
        for width in [40, 100, 52] {
            let frame = render(&mut view, &cells, width, 22);
            let screen = text(&frame);
            let first = screen
                .lines()
                .position(|line| line.contains(visible))
                .unwrap();
            let rows = screen
                .lines()
                .skip(first)
                .take_while(|line| line.starts_with("    │"))
                .count();
            let expected = if visible == "private outgoing" {
                1
            } else if width == 40 {
                4
            } else {
                3
            };
            assert_eq!(rows, expected, "{screen}");
            for y in first..first + rows {
                for x in [4, 6] {
                    let cell = &frame[(x, y as u16)];
                    if cell.symbol() != " " {
                        assert!(
                            cell.modifier.contains(ratatui::style::Modifier::DIM),
                            "{screen}"
                        );
                    }
                }
            }
            view.begin_selection(&cells, 6, first as u16, 1);
            view.extend_selection(width - 1, (first + rows - 1) as u16);
            let copied = view.selected_text(&cells).unwrap();
            assert!(
                copied.starts_with(visible) && !copied.contains('│'),
                "{copied}"
            );
            view.end_selection(&cells);
        }
        assert!(view.toggle_disclosure_at(&cells, 4, row));
        assert_eq!(turn_screen(&mut view, &cells), closed);
    }
}

#[test]
fn ag_tool_group_keeps_the_gap_after_a_prompt_when_the_call_finishes() {
    check_tool_gap(prompt("Look up the issue"), 4);
}

#[test]
fn ag_tool_group_keeps_the_gap_after_an_interruption() {
    use crate::history_cell::InterruptionNotice;

    for notice in [
        InterruptionNotice::updated().include_restart(Some(0), 430),
        InterruptionNotice::manual(None),
    ] {
        // Both notices wrap to two lines at 40 columns.
        check_tool_gap(Arc::new(notice), 3);
    }
}

fn check_tool_gap(previous: Arc<dyn HistoryCell>, expected_row: usize) {
    let mut view = TranscriptView::default();
    let mut cells = vec![previous];
    let mut lookup = call("issue");
    let live = parked_screen(&mut view, &cells, Some(&lookup));
    let row = live
        .lines()
        .position(|line| line.contains("Calling"))
        .unwrap();
    assert_eq!(row, expected_row, "{live}");
    assert_eq!(live.lines().nth(row - 1), Some(""), "{live}");

    lookup.complete(Duration::ZERO, Ok(result("Visible result")));
    cells.push(Arc::new(lookup));
    let completed = parked_screen(&mut view, &cells, None);
    assert_eq!(
        completed.lines().position(|line| line.contains("▸ Called")),
        Some(row),
        "{completed}"
    );
    assert!(view.toggle_disclosure_at(&cells, 4, row as u16));
    let expanded = parked_screen(&mut view, &cells, None);
    assert_eq!(
        expanded.lines().position(|line| line.contains("▾ Called")),
        Some(row),
        "{expanded}"
    );
}

#[test]
fn ag_click_reveals_tack_output_before_input() {
    let mut view = TranscriptView::default();
    let mut lookup = call("query-only");
    let live = parked_screen(&mut view, &[], Some(&lookup));
    assert!(live.contains("Calling tack.tack_get_issue"), "{live}");
    assert!(view.toggle_disclosure_at(&[], 4, 0));
    assert!(parked_screen(&mut view, &[], Some(&lookup)).contains("Waiting for output"));
    lookup.complete(Duration::ZERO, Ok(result("Visible result")));
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(lookup)];
    let screen = parked_screen(&mut view, &cells, None);
    assert_eq!(
        screen.matches("Called tack.tack_get_issue").count(),
        1,
        "{screen}"
    );
    assert!(
        screen.contains("Visible result") && !screen.contains("query-only"),
        "{screen}"
    );
    assert!(view.toggle_disclosure_at(&cells, 6, 1));
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.contains("query-only") && screen.contains("Visible result"),
        "{screen}"
    );
    let layout = view.layout(&cells, 0).unwrap();
    assert!(!layout.text().contains('▾'));
    view.handle_key(KeyCode::Left.into(), &cells);
    let screen = turn_screen(&mut view, &cells);
    assert!(
        !screen.contains("query-only") && screen.contains("Visible result"),
        "{screen}"
    );
}

#[test]
fn ag_expanded_json_resizes_and_copies_without_controls() {
    let mut view = TranscriptView::default();
    let mut lookup = call("issue");
    let record = json!({"title":"Visible result","count":2,"done":false});
    lookup.complete(
        Duration::ZERO,
        Ok(CallToolResult {
            content: vec![],
            structured_content: Some(record.clone()),
            is_error: None,
            meta: None,
        }),
    );
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(lookup)];
    parked_screen(&mut view, &cells, None);
    assert!(view.toggle_disclosure_at(&cells, 4, 0));
    for width in [80, 36, 80] {
        let frame = render(&mut view, &cells, width, 12);
        let screen = text(&frame);
        let first = screen.lines().position(|line| line.contains('{')).unwrap() as u16;
        let last = screen.lines().position(|line| line.contains('}')).unwrap() as u16;
        assert_eq!(first == last, width == 80, "{screen}");
        if width == 36 {
            assert!(
                screen.contains("│   \"count\": 2, \"done\": false"),
                "{screen}"
            );
        }
        view.begin_selection(&cells, 6, first, 1);
        view.extend_selection(width - 1, last);
        let copied = view.selected_text(&cells).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&copied).unwrap(),
            record
        );
        view.end_selection(&cells);
    }
}

#[test]
fn ag_concurrent_results_keep_their_controls_after_completion() {
    let pending = crate::history_cell::ActiveMcpCalls::default();
    pending.start(call("one"));
    pending.start(call("two"));
    let mut view = TranscriptView::default();
    parked_screen(&mut view, &[], Some(&pending));
    assert!(view.toggle_disclosure_at(&[], 4, 0));
    parked_screen(&mut view, &[], Some(&pending));
    assert!(view.toggle_disclosure_at(&[], 6, 2));
    pending.complete("two", Duration::ZERO, Ok(result("second result")));
    let screen = parked_screen(&mut view, &[], Some(&pending));
    assert!(screen.contains("second result"), "{screen}");
    pending.complete("one", Duration::ZERO, Ok(result("first result")));
    let cells: Vec<Arc<dyn HistoryCell>> = pending
        .take_completed()
        .into_iter()
        .map(|cell| Arc::new(cell) as Arc<dyn HistoryCell>)
        .collect();
    parked_screen(&mut view, &cells, None);
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.contains("second result") && !screen.contains("first result"),
        "{screen}"
    );
}

#[test]
fn ag_each_call_in_one_cell_has_independent_controls() {
    let mut group = ComputerActivityCell::default();
    group.complete(call("one"), Duration::ZERO, Ok(result("first answer")));
    group.complete(call("two"), Duration::ZERO, Ok(result("second answer")));
    let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(group)];
    let mut view = TranscriptView::default();
    parked_screen(&mut view, &cells, None);
    assert!(view.toggle_disclosure_at(&cells, 4, 0));
    let screen = turn_screen(&mut view, &cells);
    assert!(!screen.contains("answer"), "{screen}");
    assert!(view.toggle_disclosure_at(&cells, 6, 2));
    let screen = turn_screen(&mut view, &cells);
    assert!(
        !screen.contains("first answer") && screen.contains("second answer"),
        "{screen}"
    );
    view.handle_key(KeyCode::Down.into(), &cells);
    view.handle_key(KeyCode::Enter.into(), &cells);
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.contains("\"two\"") && !screen.contains("\"one\""),
        "{screen}"
    );
    assert!(view.toggle_disclosure_at(&cells, 6, 1));
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.contains("first answer") && screen.contains("second answer"),
        "{screen}"
    );
    assert!(
        screen.contains("\"two\"") && !screen.contains("\"one\""),
        "{screen}"
    );
    let row = screen
        .lines()
        .position(|line| line.contains("second answer"))
        .unwrap() as u16;
    detail_tests::click(&mut view, &cells, 12, row);
    detail_tests::expire_click(&mut view, &cells);
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.contains("first answer") && !screen.contains("second answer"),
        "{screen}"
    );
}
