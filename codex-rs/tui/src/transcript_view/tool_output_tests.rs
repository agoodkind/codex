use super::*;
use crate::history_cell::ComputerActivityCell;
use crate::history_cell::McpInvocation;
use crate::history_cell::McpToolCallCell;
use codex_protocol::mcp::CallToolResult;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;

#[test]
fn ag_subagent_dropdown_shows_only_the_selected_message() {
    use codex_app_server_protocol::SubAgentActivityKind;
    use codex_app_server_protocol::ThreadItemPayload;
    use codex_protocol::items::SubAgentActivityMessage::Received;
    use codex_protocol::items::SubAgentActivityMessage::Sent;

    let agent = codex_protocol::ThreadId::new();
    let events = [
        (
            SubAgentActivityKind::Started,
            Some(Sent("Build it".into())),
            "Spawned",
            "Build it",
        ),
        (
            SubAgentActivityKind::Interacted,
            Some(Sent("Check it".into())),
            "Sent message to",
            "Check it",
        ),
        (
            SubAgentActivityKind::Interacted,
            Some(Received("Checking".into())),
            "Received message from",
            "Checking",
        ),
        (
            SubAgentActivityKind::Completed,
            Some(Received("**Done**".into())),
            "Completed",
            "Done",
        ),
        (
            SubAgentActivityKind::Interrupted,
            None,
            "Interrupted",
            "Task: /root/reviewer",
        ),
    ];
    let cells: Vec<Arc<dyn HistoryCell>> = events
        .iter()
        .enumerate()
        .map(|(index, (kind, message, _, _))| {
            let item = ThreadItemPayload::SubAgentActivity {
                id: index.to_string(),
                kind: *kind,
                agent_thread_id: agent.to_string(),
                agent_path: "/root/reviewer".into(),
                model: Some("Luna".into()),
                reasoning_effort: None,
                message: message.clone(),
            };
            Arc::new(
                crate::multi_agents::sub_agent_activity_history_cell(&item, |_| {
                    crate::multi_agents::AgentMetadata {
                        agent_nickname: Some("Pauli".into()),
                        agent_role: None,
                    }
                })
                .unwrap(),
            ) as Arc<dyn HistoryCell>
        })
        .collect();
    let mut view = TranscriptView::default();
    parked_screen(&mut view, &cells, None);
    for (_, _, action, body) in events {
        let title = format!("{action} Pauli (Reviewer) [Luna]");
        let closed = text(&render(&mut view, &cells, 80, 22));
        assert!(!closed.contains(body), "{closed}");
        let row = closed
            .lines()
            .position(|line| line.contains(&format!("▸ {title}")))
            .unwrap_or_else(|| panic!("{closed}")) as u16;
        assert!(closed.lines().nth(row as usize).unwrap().starts_with("▸ "));
        if row > 0 {
            assert!(
                closed
                    .lines()
                    .nth(row as usize - 1)
                    .unwrap()
                    .trim()
                    .is_empty()
            );
        }
        assert_eq!(
            view.disclosure_hover_area((0, row).into()).unwrap().width,
            1
        );
        assert!(view.toggle_disclosure_at(&cells, 0, row));
        let frame = render(&mut view, &cells, 80, 22);
        let opened = text(&frame);
        assert!(opened.contains(&format!("▾ {title}")), "{opened}");
        for suffix in ["(Reviewer)", "[Luna]"] {
            let x = title.find(suffix).unwrap() as u16 + 2;
            assert!(
                frame[(x, row)]
                    .modifier
                    .contains(ratatui::style::Modifier::DIM)
            );
        }
        assert!(
            opened.lines().any(|line| line == format!("│ {body}")),
            "{opened}"
        );
        assert_eq!(opened.matches('│').count(), 1);
        assert!(
            !frame[(4, row)]
                .modifier
                .contains(ratatui::style::Modifier::DIM)
        );
        assert!(
            frame[(2, row + 1)]
                .modifier
                .contains(ratatui::style::Modifier::DIM)
        );
        assert!(view.toggle_disclosure_at(&cells, 4, row));
    }
}

#[test]
fn ag_agent_wait_shows_duration_and_target_once() {
    use codex_app_server_protocol::CollabAgentToolCallStatus;
    use codex_app_server_protocol::ThreadItemPayload;
    let agent = codex_protocol::ThreadId::new();
    for (receivers, target) in [
        (Vec::new(), "Any agent update or new input"),
        (vec![agent.to_string()], "Pauli"),
    ] {
        let wait = |status, end| {
            let item = ThreadItemPayload::CollabAgentToolCall {
                id: "wait".into(),
                tool: codex_app_server_protocol::CollabAgentTool::Wait,
                status,
                sender_thread_id: "parent".into(),
                receiver_thread_ids: receivers.clone(),
                agents_states: Default::default(),
                prompt: None,
                model: None,
                reasoning_effort: None,
            };
            Arc::new(
                crate::multi_agents::CollabHistoryCell::timed_wait(
                    &item,
                    Some(1000),
                    end,
                    end.is_none(),
                    |_| crate::multi_agents::AgentMetadata {
                        agent_nickname: Some("Pauli".into()),
                        agent_role: None,
                    },
                )
                .unwrap(),
            ) as Arc<dyn HistoryCell>
        };
        let mut cells = vec![wait(CollabAgentToolCallStatus::InProgress, None)];
        let mut view = TranscriptView::default();
        let live = parked_screen(&mut view, &cells, None);
        assert!(live.contains("▸ Waiting for "), "{live}");
        let row = live
            .lines()
            .position(|line| line.contains("Waiting"))
            .unwrap() as u16;
        assert!(view.toggle_disclosure_at(&cells, 4, row));
        let opened = turn_screen(&mut view, &cells);
        assert!(opened.contains(target), "{opened}");
        cells.push(wait(CollabAgentToolCallStatus::Completed, Some(4000)));
        parked_screen(&mut view, &cells, None);
        let done = turn_screen(&mut view, &cells);
        assert!(done.contains("▾ Waited for 3s"), "{done}");
        assert!(!done.contains("Waiting"), "{done}");
        assert!(done.contains(target), "{done}");
    }
}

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
    for relation in ["Main chat", "Side chat", "External chat"] {
        check_thread_message_disclosures(relation);
    }
}

fn assert_bright_title(buffer: &ratatui::buffer::Buffer, row: usize, column: u16, relation: &str) {
    let mut title = String::new();
    for y in row as u16..buffer.area.height {
        if y > row as u16 {
            title.push(' ');
        }
        for x in column..buffer.area.width {
            let cell = &buffer[(x, y)];
            assert!(
                !cell.modifier.contains(ratatui::style::Modifier::DIM),
                "{title}"
            );
            title.push_str(cell.symbol());
            if title.ends_with(')') {
                assert!(
                    title
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .ends_with(&format!("({relation})")),
                    "{title}"
                );
                return;
            }
        }
    }
    panic!("Missing chat relationship in {title}");
}

fn check_thread_message_disclosures(relation: &str) {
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
                "<codex_delegation>\n  <source_thread_id>{id}</source_thread_id>\n  <source_chat>{relation}</source_chat>\n  <input>{body}</input>\n</codex_delegation>"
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
            structured_content: Some(json!({"threadId":id,"targetChat":relation})),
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
            assert_bright_title(&buffer, row, column, relation);
        }
    }
    let closed = turn_screen(&mut view, &cells);
    assert!(closed.contains(&format!("({relation})")), "{closed}");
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
            let (row, title) = screen
                .lines()
                .enumerate()
                .find(|(_, line)| line.contains("▾ "))
                .unwrap();
            assert_bright_title(&frame, row, title.find('▾').unwrap() as u16, relation);
            let first = screen
                .lines()
                .position(|line| line.contains(visible))
                .unwrap();
            let rows = screen
                .lines()
                .skip(first)
                .take_while(|line| line.starts_with('│'))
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
                for x in [0, 2] {
                    let cell = &frame[(x, y as u16)];
                    if cell.symbol() != " " {
                        assert!(
                            cell.modifier.contains(ratatui::style::Modifier::DIM),
                            "{screen}"
                        );
                    }
                }
            }
            view.begin_selection(&cells, 2, first as u16, 1);
            view.extend_selection(width - 1, (first + rows - 1) as u16);
            let copied = view.selected_text(&cells).unwrap();
            let expected_copy = if visible == "private outgoing" {
                visible
            } else {
                "First reply\n\nThis paragraph wraps in a narrow terminal."
            };
            assert_eq!(copied, expected_copy);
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
