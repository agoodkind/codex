use super::*;
use pretty_assertions::assert_eq;
use std::time::Duration;

fn failed(id: &str, name: &str) -> Arc<dyn HistoryCell> {
    let mut cell = new_active_exec_command(
        id.into(),
        vec!["git".into(), "show".into(), format!("HEAD:{name}")],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    assert!(cell.complete_call(
        id,
        CommandOutput::new(128, "fatal: missing path".into()),
        Duration::ZERO
    ));
    Arc::new(cell)
}

#[test]
fn ag_tool_updates_keep_the_command_count_in_place() {
    use crate::history_cell::McpInvocation;
    use crate::history_cell::McpToolCallCell;
    use codex_protocol::mcp::CallToolResult;
    let mut cells = vec![cell("Earlier text")];
    for (i, cmd) in ["echo x", "setopt", "pwd", "date", "uname", "hostname"]
        .iter()
        .enumerate()
    {
        cells.push(command(&i.to_string(), cmd, ""));
    }
    let mut view = TranscriptView::default();
    let before = parked_screen(&mut view, &cells, None);
    let mut call = McpToolCallCell::new(
        "peek".into(),
        McpInvocation {
            server: "automations".into(),
            tool: "peek".into(),
            arguments: None,
            environment_id: None,
        },
        false,
    );
    let pending = parked_screen(&mut view, &cells, Some(&call));
    call.complete(
        Duration::ZERO,
        Ok(CallToolResult {
            content: vec![],
            structured_content: None,
            is_error: None,
            meta: None,
        }),
    );
    cells.push(Arc::new(call));
    let after = parked_screen(&mut view, &cells, None);
    for screen in [&before, &pending, &after] {
        assert!(screen.contains("▸ Ran 6 commands"), "{screen}");
        assert_eq!(
            screen.lines().position(|s| s.contains("Earlier text")),
            before.lines().position(|s| s.contains("Earlier text"))
        );
    }
    assert_eq!(pending, before);
    assert!(after.contains("called"), "{after}");
}

#[test]
fn ag_closed_lookups_show_the_action_or_command() {
    for (script, output, heading) in [
        (
            "gh pr view",
            "no pull requests found for branch topic",
            "gh pr view",
        ),
        ("rg needle src", "", "Searched files"),
        ("pgrep missing", "", "Checked processes"),
    ] {
        let mut lookup = new_active_exec_command(
            "lookup".into(),
            vec!["zsh".into(), "-lc".into(), script.into()],
            Vec::new(),
            CommandExecutionSource::Agent,
            None,
            false,
        );
        assert!(lookup.complete_call(
            "lookup",
            CommandOutput::new(1, output.into()),
            Duration::ZERO
        ));
        let mut cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(lookup)];
        let mut view = TranscriptView::default();
        assert_eq!(
            parked_screen(&mut view, &cells, None).trim(),
            format!("▸ {heading}")
        );
        cells.insert(0, command("pwd", "pwd", ""));
        let mut group = TranscriptView::default();
        let mixed = parked_screen(&mut group, &cells, None);
        assert!(
            mixed.contains(&format!("Ran pwd and {}", heading.to_ascii_lowercase())),
            "{mixed}"
        );
    }
    let searches = [command("search", "gh search prs widgets", "[]")];
    let mut view = TranscriptView::default();
    assert_eq!(
        parked_screen(&mut view, &searches, None).trim(),
        "▸ Searched PRs"
    );
}

#[test]
fn ag_completed_runs_increment_in_place() {
    let mut cells: Vec<_> = (0..10)
        .map(|i| cell(format!("Earlier message {i}")))
        .collect();
    let mut view = TranscriptView::default();
    for i in 0..32 {
        cells.push(command(&format!("cmd-{i}"), "pwd", ""));
    }
    let mut active = new_active_exec_command(
        "long".into(),
        vec!["run-api-tests".into(), "--test-parallel-safety".repeat(50)],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    let before = parked_screen(&mut view, &cells, None);
    assert!(before.contains("Ran 32 commands"), "{before}");
    assert_eq!(before.lines().count(), 8);
    assert!(before.contains("Earlier message 9"), "{before}");
    assert_eq!(parked_screen(&mut view, &cells, Some(&active)), before);
    assert!(active.complete_call("long", CommandOutput::new(0, String::new()), Duration::ZERO));
    cells.push(Arc::new(active));
    assert_eq!(
        parked_screen(&mut view, &cells, None),
        before.replace("32", "33")
    );
    cells.push(command("read", "git show HEAD:runner.py", ""));
    assert_eq!(
        parked_screen(&mut view, &cells, None),
        before.replace("32", "34")
    );
    cells.push(cell("New message"));
    cells.push(command("next", "pwd", ""));
    let next = parked_screen(&mut view, &cells, None);
    assert!(
        next.contains("Ran 34 commands")
            && next.contains("New message")
            && next.contains("Ran pwd"),
        "{next}"
    );
}

#[test]
fn ag_count_repeated_changes_in_their_first_slot() {
    let mut cells = vec![
        command(
            "tree1",
            "git worktree add --detach /tmp/rust-drain HEAD",
            "",
        ),
        command("branch1", "git branch example", ""),
        command(
            "tree2",
            "git worktree add --detach /tmp/rust-transfer HEAD",
            "",
        ),
        command("branch2", "git branch second", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let mixed = text(&render(&mut view, &cells, 92, 16));
    assert!(
        mixed.contains("Created 2 worktrees and 2 branches"),
        "{mixed}"
    );
    let mut hidden = vec![
        command("tree", "git worktree add --detach /tmp/demo HEAD", ""),
        command("remove", "git worktree remove /tmp/demo", ""),
    ];
    hidden.extend([cells[1].clone(), cells[3].clone()]);
    let mut more = TranscriptView::default();
    more.sync_turn_details(&hidden, true, None);
    let screen = text(&render(&mut more, &hidden, 100, 16));
    assert!(screen.contains("ran 2 tools"), "{screen}");
    cells.remove(3);
    cells.remove(1);
    for index in 0..24 {
        cells.push(command(&format!("other-{index}"), "git status", ""));
    }
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let closed = text(&render(&mut view, &cells, 70, 36));
    assert!(
        closed.contains("Created 2 worktrees, ran 24 tools"),
        "{closed}"
    );
    let pending = new_active_exec_command(
        "pending".into(),
        vec!["run-api-tests".into(), "--test-parallel-safety".repeat(50)],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    let mut live = TranscriptView::default();
    let before = parked_screen(&mut live, &cells, None);
    assert_eq!(parked_screen(&mut live, &cells, Some(&pending)), before);
    let y = closed
        .lines()
        .position(|s| s.contains("Created 2"))
        .unwrap();
    assert!(view.toggle_disclosure_at(&cells, 4, y as u16));
    let open = text(&render(&mut view, &cells, 90, 36));
    assert!(
        open.contains("Ran 26 commands")
            && open.contains("rust-drain")
            && open.contains("rust-transfer"),
        "{open}"
    );
}

#[test]
fn ag_command_groups_update_in_first_seen_order() {
    let cells = vec![
        failed("a", "one"),
        command("b", "cargo fmt", ""),
        failed("c", "two"),
        command("d", "cargo check", ""),
    ];
    let mut view = TranscriptView::default();
    for (n, expected) in [
        (1, "Tried to view one at HEAD"),
        (2, "Tried to view one at HEAD and ran cargo fmt"),
        (3, "Tried 2 commands and ran cargo fmt"),
        (4, "Tried 2 commands and ran 2 commands"),
    ] {
        view.sync_turn_details(&cells[..n], true, None);
        let screen = text(&render(&mut view, &cells[..n], 90, 15));
        assert!(screen.contains(expected), "{screen}");
        assert_eq!(
            screen.lines().filter(|s| !s.trim().is_empty()).count(),
            1,
            "{screen}"
        );
    }
    let mut reverse = TranscriptView::default();
    let order = vec![cells[1].clone(), cells[0].clone(), cells[3].clone()];
    reverse.sync_turn_details(&order, true, None);
    let closed = text(&render(&mut reverse, &order, 90, 15));
    assert!(
        closed.contains("Ran 2 commands and tried to view one at HEAD"),
        "{closed}"
    );
    let row = closed.lines().position(|s| s.contains("Ran 2")).unwrap() as u16;
    assert!(reverse.toggle_disclosure_at(&order, 4, row));
    let open = text(&render(&mut reverse, &order, 90, 15));
    assert!(
        open.find("Ran cargo fmt").unwrap()
            < open.find("Tried to view one at HEAD (exit 128)").unwrap(),
        "{open}"
    );
    assert!(
        open.find("Tried to view").unwrap() < open.find("Ran cargo check").unwrap(),
        "{open}"
    );
}

#[test]
fn ag_queued_results_match_individual_updates_on_the_next_frame() {
    let cells = vec![
        cell("Previous answer"),
        failed("a", "one"),
        command("b", "cargo fmt", ""),
        failed("c", "two"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells[..2], true, None);
    let first = text(&render(&mut view, &cells[..2], 42, 14));
    assert!(first.contains("Tried to view one"), "{first}");
    view.sync_turn_details(&cells[..3], true, None);
    view.sync_turn_details(&cells, true, None);
    let combined = text(&render(&mut view, &cells, 42, 14));
    assert!(
        combined.contains("Tried 2 commands and ran cargo fmt"),
        "{combined}"
    );
    assert_eq!(
        first.lines().position(|s| s.contains("Previous answer")),
        combined.lines().position(|s| s.contains("Previous answer"))
    );
    let mut replay = TranscriptView::default();
    replay.sync_turn_details(&cells, true, None);
    assert_eq!(text(&render(&mut replay, &cells, 42, 14)), combined);
}
