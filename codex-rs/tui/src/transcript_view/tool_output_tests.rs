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
}
