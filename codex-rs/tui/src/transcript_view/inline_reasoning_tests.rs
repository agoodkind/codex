use super::*;
use codex_config::types::InlineReasoningMode as Mode;
use pretty_assertions::assert_eq;

fn toggle(view: &mut TranscriptView, cells: &[Arc<dyn HistoryCell>], label: &str) {
    let screen = turn_screen(view, cells);
    let row = screen
        .lines()
        .position(|line| line.contains(label))
        .expect(label);
    assert!(view.toggle_disclosure_at(cells, 4, row as u16), "{screen}");
}

#[test]
fn ag_inline_reasoning_modes_follow_the_summary_through_completion() {
    let cwd = std::path::Path::new(".");
    let mut inline = crate::history_cell::InlineReasoning::default();
    inline.append(cwd, "Checking sources.");
    assert!(inline.reserve("summary"));
    let live: Arc<dyn HistoryCell> = Arc::new(inline.clone());
    let summary = vec!["Checking sources. Finished.".to_owned()];
    let mut reasoning = crate::history_cell::new_reasoning_summary_block(summary.clone(), cwd);
    reasoning.set_source_item_id("summary".into());
    inline.replace(cwd, &summary);
    inline.timing(Some(1000), Some(13000));
    reasoning.finish_inline(inline);
    let completed: Arc<dyn HistoryCell> = Arc::new(*reasoning);
    for (mode, active, done, toggle_live) in [
        (Mode::Collapsed, "▸ Thinking", "▸ Thought", false),
        (Mode::Collapsed, "▸ Thinking", "▾ Thought", true),
        (Mode::CollapseOnCompletion, "▾ Thinking", "▸ Thought", false),
        (Mode::Expanded, "▾ Thinking", "▾ Thought", false),
        (Mode::Expanded, "▾ Thinking", "▸ Thought", true),
        (Mode::AlwaysExpanded, "Thinking", "Thought", false),
    ] {
        let mut view = TranscriptView::default();
        view.set_inline_reasoning_mode(mode);
        let mut cells = vec![Arc::clone(&live)];
        let screen = turn_screen(&mut view, &cells);
        assert!(screen.contains(active), "{screen}");
        assert_eq!(
            screen.contains("Checking sources."),
            !active.starts_with('▸')
        );
        if toggle_live {
            toggle(&mut view, &cells, active);
            turn_screen(&mut view, &cells);
        }
        view.replace_range(&cells, 0..1, &completed);
        cells[0] = Arc::clone(&completed);
        let screen = turn_screen(&mut view, &cells);
        assert!(screen.contains(&format!("{done} for 12s")), "{screen}");
        assert_eq!(
            screen.contains("Finished."),
            !done.starts_with('▸'),
            "{screen}"
        );
        if mode == Mode::AlwaysExpanded {
            assert!(!screen.contains('▾'));
            let row = screen.lines().position(|line| line.contains(done)).unwrap();
            assert!(!view.toggle_disclosure_at(&cells, 4, row as u16));
            view.set_inline_reasoning_mode(Mode::Collapsed);
            let collapsed = turn_screen(&mut view, &cells);
            assert!(collapsed.contains("▸ Thought for 12s"), "{collapsed}");
            assert!(!collapsed.contains("Finished."));
        }
    }
}

#[test]
fn ag_inline_reasoning_aligns_with_tool_arrows_when_wrapped() {
    let cwd = std::path::Path::new(".");
    let summary = vec!["Checking sources before running tests.".to_string()];
    let mut inline = crate::history_cell::InlineReasoning::default();
    inline.replace(cwd, &summary);
    assert!(inline.reserve("summary"));
    let mut completed = crate::history_cell::new_reasoning_summary_block(summary, cwd);
    completed.set_source_item_id("summary".into());
    completed.finish_inline(inline.clone());
    let tool = Arc::new(crate::exec_cell::new_active_exec_command(
        "test".into(),
        vec!["just".into(), "test".into()],
        Vec::new(),
        codex_app_server_protocol::CommandExecutionSource::Agent,
        None,
        false,
    ));
    let live: Arc<dyn HistoryCell> = Arc::new(inline);
    for (heading, thought) in [("Thinking", live), ("Thought", Arc::new(*completed))] {
        let cells = vec![thought, tool.clone()];
        let mut view = TranscriptView::default();
        view.set_inline_reasoning_mode(Mode::AlwaysExpanded);
        view.sync_turn_details(&cells, true, None);
        for width in [32, 12] {
            let screen = text(&render(&mut view, &cells, width, 24));
            let arrow = screen
                .lines()
                .find_map(|line| line.find('▸'))
                .expect("tool arrow");
            let mut lines = screen.lines().filter(|line| !line.trim().is_empty());
            let title = lines.next().expect("reasoning heading");
            assert_eq!(title.find(heading), Some(arrow), "{screen}");
            let body = lines
                .take_while(|line| !line.contains('▸'))
                .collect::<Vec<_>>();
            assert!(body.len() > 1, "{screen}");
            for line in body {
                assert_eq!(line.len() - line.trim_start().len(), arrow, "{screen}");
            }
        }
    }
}

#[test]
fn ag_inline_reasoning_stays_visible_between_calls_and_after_completion() {
    let cwd = std::path::Path::new(".");
    let summary = vec!["Checking sources.".to_string()];
    let mut inline = crate::history_cell::InlineReasoning::default();
    inline.replace(cwd, &summary);
    let mut reasoning = crate::history_cell::new_reasoning_summary_block(summary, cwd);
    reasoning.set_source_item_id("summary".into());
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
        screen.find("first").unwrap() < screen.find("▸ Thought").unwrap(),
        "{screen}"
    );
    assert!(
        screen.find("▸ Thought").unwrap() < screen.find("second").unwrap(),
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
    assert!(!screen.contains("Checking"), "{screen}");
    toggle(&mut view, &cells, "▸ Thought");
    let screen = turn_screen(&mut view, &cells);
    assert!(screen.contains("▾ Thought"), "{screen}");
    assert_eq!(screen.matches("Checking sources.").count(), 1);
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("Checking"))
        .unwrap();
    let column = line.chars().position(|c| c == 'C').unwrap();
    view.begin_selection(&cells, column as u16, row as u16, 2);
    assert_eq!(view.selected_text(&cells).as_deref(), Some("Checking"));
    view.end_selection(&cells);
    toggle(&mut view, &cells, "▾ Thought");
    assert!(!turn_screen(&mut view, &cells).contains("Checking"));
    view.begin_search();
    view.paste_search("Checking");
    while view.advance_search(&cells) {}
    assert_eq!(view.search.match_anchor().unwrap().index, 2);
    assert!(turn_screen(&mut view, &cells).contains("Checking sources."));
}
