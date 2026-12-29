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

fn thought(id: &str, start: i64, end: Option<i64>) -> Arc<dyn HistoryCell> {
    let cwd = std::path::Path::new(".");
    let body = vec![format!("Reviewing {id}.")];
    let mut inline = crate::history_cell::InlineReasoning::default();
    inline.replace(cwd, &body);
    inline.timing(Some(start), end);
    assert!(inline.reserve(id));
    if end.is_none() {
        return Arc::new(inline);
    }
    let mut summary = crate::history_cell::new_reasoning_summary_block(body, cwd);
    summary.set_source_item_id(id.into());
    summary.finish_inline(inline);
    Arc::new(*summary)
}

#[test]
fn ag_adjacent_thoughts_sum_durations_and_stop_at_visible_output() {
    let cells = vec![
        thought("files", 1000, Some(2500)),
        thought("tests", 4000, Some(10500)),
        thought("results", 11000, Some(20000)),
        cell("Approval required"),
        thought("permissions", 22000, Some(27000)),
    ];
    let mut view = TranscriptView::default();
    let screen = turn_screen(&mut view, &cells);
    assert_eq!(screen.matches("▸ Thought").count(), 2, "{screen}");
    assert!(screen.contains("▸ Thought for 17s"), "{screen}");
    assert!(screen.contains("▸ Thought for 5s"), "{screen}");
    toggle(&mut view, &cells, "17s");
    let screen = turn_screen(&mut view, &cells);
    let visible = screen
        .lines()
        .filter(|line| line.contains("Reviewing"))
        .collect::<Vec<_>>();
    assert_eq!(visible.len(), 3, "{screen}");
    assert!(visible[0].contains("files"));
    assert!(visible[1].contains("tests"));
    assert!(visible[2].contains("results"));
    toggle(&mut view, &cells, "17s");
    view.begin_search();
    view.paste_search("results");
    while view.advance_search(&cells) {}
    assert!(turn_screen(&mut view, &cells).contains("Reviewing results."));
}

#[test]
fn ag_adjacent_thoughts_need_complete_timing_for_a_total() {
    let mut view = TranscriptView::default();
    let mut cells = vec![
        thought("first", 1000, Some(1350)),
        thought("second", 4000, Some(4500)),
    ];
    assert!(turn_screen(&mut view, &cells).contains("Thought for <1s"));
    cells.push(thought("untimed", 0, Some(9000)));
    let screen = turn_screen(&mut view, &cells);
    assert_eq!(screen.trim(), "▸ Thought");
}

#[test]
fn ag_adjacent_thoughts_follow_streaming_and_completion() {
    for mode in [
        Mode::Collapsed,
        Mode::CollapseOnCompletion,
        Mode::LatestExpanded,
        Mode::Expanded,
        Mode::AlwaysExpanded,
    ] {
        let mut view = TranscriptView::default();
        view.set_inline_reasoning_mode(mode);
        let mut cells = vec![thought("files", 1000, Some(2000))];
        assert!(turn_screen(&mut view, &cells).contains("Thought for 1s"));
        cells.push(thought("tests", 3000, None));
        let active = turn_screen(&mut view, &cells);
        assert!(active.contains("Thinking"), "{active}");
        assert!(!active.contains("Thought"), "{active}");
        assert_eq!(active.contains("Reviewing tests."), mode != Mode::Collapsed);
        if mode == Mode::Collapsed {
            toggle(&mut view, &cells, "Thinking");
        }
        let finished = thought("tests", 3000, Some(9000));
        view.replace_range(&cells, 1..2, &finished);
        cells[1] = finished;
        let done = turn_screen(&mut view, &cells);
        assert!(done.contains("Thought for 7s"), "{done}");
        assert_eq!(done.matches("Thought").count(), 1);
        assert_eq!(
            done.contains("Reviewing tests."),
            mode != Mode::CollapseOnCompletion
        );
    }
}

#[test]
fn ag_adjacent_thoughts_split_when_intervening_work_opens() {
    let mut command = crate::exec_cell::new_active_exec_command(
        "check".into(),
        vec!["just".into(), "check".into()],
        Vec::new(),
        codex_app_server_protocol::CommandExecutionSource::Agent,
        None,
        false,
    );
    command.complete_call(
        "check",
        crate::exec_cell::CommandOutput::new(0, "done".into()),
        std::time::Duration::ZERO,
    );
    let cells = vec![
        prompt("Check the files"),
        thought("files", 1000, Some(2000)),
        Arc::new(command),
        thought("results", 3000, Some(9000)),
        assistant_message(
            "Done.",
            Some(codex_protocol::models::MessagePhase::FinalAnswer),
        ),
        Arc::new(crate::history_cell::FinalMessageSeparator::new(
            Some(10),
            None,
        )),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let closed = turn_screen(&mut view, &cells);
    assert!(closed.contains("▸ Thought for 7s"), "{closed}");
    toggle(&mut view, &cells, "Worked for");
    let opened = turn_screen(&mut view, &cells);
    assert!(opened.contains("▸ Thought for 1s"), "{opened}");
    assert!(opened.contains("▸ Thought for 6s"), "{opened}");
    assert!(!opened.contains("Thought for 7s"), "{opened}");

    view.set_inline_reasoning_mode(Mode::LatestExpanded);
    let split = turn_screen(&mut view, &cells);
    assert!(!split.contains("Reviewing files."), "{split}");
    assert!(split.contains("Reviewing results."), "{split}");
    toggle(&mut view, &cells, "Worked for");
    let grouped = turn_screen(&mut view, &cells);
    assert!(grouped.contains("▾ Thought for 7s"), "{grouped}");
    assert!(grouped.contains("Reviewing files."), "{grouped}");
    assert!(grouped.contains("Reviewing results."), "{grouped}");
}

#[test]
fn ag_latest_thought_stays_open_until_the_next_thought() {
    let mut view = TranscriptView::default();
    view.set_inline_reasoning_mode(Mode::LatestExpanded);
    let mut cells = vec![
        prompt("Check the files"),
        thought("files", 1000, Some(2000)),
    ];
    for id in ["first", "second"] {
        cells.push(Arc::new(crate::history_cell::new_web_search_call(
            id.into(),
            id.into(),
            codex_app_server_protocol::WebSearchAction::Other,
        )));
        view.sync_turn_details(&cells, true, None);
        let screen = turn_screen(&mut view, &cells);
        assert!(screen.contains("Reviewing files."), "{screen}");
    }
    cells.push(assistant_message(
        "Done.",
        Some(codex_protocol::models::MessagePhase::FinalAnswer),
    ));
    cells.push(Arc::new(crate::history_cell::FinalMessageSeparator::new(
        Some(10),
        None,
    )));
    cells.push(prompt("Check the tests"));
    view.sync_turn_details(&cells, true, None);
    let screen = turn_screen(&mut view, &cells);
    assert!(screen.contains("Reviewing files."), "{screen}");

    cells.push(thought("tests", 3000, None));
    view.sync_turn_details(&cells, true, None);
    let screen = turn_screen(&mut view, &cells);
    assert!(screen.contains("▸ Thought for 1s"), "{screen}");
    assert!(!screen.contains("Reviewing files."), "{screen}");
    assert!(screen.contains("Reviewing tests."), "{screen}");
    toggle(&mut view, &cells, "Thought for 1s");
    toggle(&mut view, &cells, "Thinking");
    let screen = turn_screen(&mut view, &cells);
    assert!(screen.contains("Reviewing files."), "{screen}");
    assert!(!screen.contains("Reviewing tests."), "{screen}");

    let mut reopened = TranscriptView::default();
    reopened.set_inline_reasoning_mode(Mode::LatestExpanded);
    reopened.sync_turn_details(&cells, true, None);
    let screen = turn_screen(&mut reopened, &cells);
    assert!(!screen.contains("Reviewing files."), "{screen}");
    assert!(screen.contains("Reviewing tests."), "{screen}");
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
        (Mode::LatestExpanded, "▾ Thinking", "▾ Thought", false),
        (Mode::LatestExpanded, "▾ Thinking", "▸ Thought", true),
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
