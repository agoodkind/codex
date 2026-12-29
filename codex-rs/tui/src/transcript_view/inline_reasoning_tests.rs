use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_inline_reasoning_stays_visible_between_calls_and_after_completion() {
    let cwd = std::path::Path::new(".");
    let summary = vec!["Checking sources.".to_string()];
    let mut inline = crate::history_cell::InlineReasoning::default();
    inline.replace(cwd, &summary);
    let mut reasoning = crate::history_cell::new_reasoning_summary_block(summary, cwd);
    reasoning.finish_inline(inline);
    let lookup = |id: &str| {
        Arc::new(crate::history_cell::new_web_search_call(
            id.into(),
            id.into(),
            codex_app_server_protocol::WebSearchAction::Other,
        ))
    };
    let mut cells = vec![
        prompt("Check the manuals"),
        lookup("first"),
        Arc::new(*reasoning),
        lookup("second"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = turn_screen(&mut view, &cells);
    assert!(
        screen.find("first").unwrap() < screen.find("Checking").unwrap(),
        "{screen}"
    );
    assert!(
        screen.find("Checking").unwrap() < screen.find("second").unwrap(),
        "{screen}"
    );
    cells.push(assistant_message(
        "Finished.",
        Some(codex_protocol::models::MessagePhase::FinalAnswer),
    ));
    cells.push(Arc::new(crate::history_cell::FinalMessageSeparator::new(
        Some(10),
        None,
    )));
    view.sync_turn_details(&cells, true, None);
    let screen = text(&render(&mut view, &cells, 48, 22));
    assert!(screen.contains("Worked for 10s"), "{screen}");
    assert!(screen.contains("Thought"), "{screen}");
    assert_eq!(screen.matches("Checking sources.").count(), 1);
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("Checking"))
        .unwrap();
    view.begin_selection(&cells, line.find("Checking").unwrap() as u16, row as u16, 2);
    assert_eq!(view.selected_text(&cells).as_deref(), Some("Checking"));
    view.begin_search();
    view.paste_search("Checking");
    while view.advance_search(&cells) {}
    assert_eq!(view.search.match_anchor().unwrap().index, 2);
}
