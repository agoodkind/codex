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
    assert!(after.contains("+1 more"), "{after}");
}

#[test]
fn ag_closed_lookups_show_the_action_or_command() {
    for (script, output, heading) in [
        (
            "gh pr view",
            "no pull requests found for branch \"feat/delegation-mode\"",
            "Checked PR for feat/delegation-mode",
        ),
        ("rg needle src", "", "Searched src for needle"),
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
        view.sync_turn_details(&cells, true, None);
        assert_eq!(
            text(&render(&mut view, &cells, 90, 8)).trim(),
            format!("▸ {heading}")
        );
        cells.insert(0, command("pwd", "pwd", ""));
        let mut group = TranscriptView::default();
        group.sync_turn_details(&cells, true, None);
        let mixed = text(&render(&mut group, &cells, 90, 8));
        assert!(mixed.contains(&format!("Ran pwd, {heading}")), "{mixed}");
    }
    let searches = [command("search", "gh search prs widgets", "[]")];
    let mut view = TranscriptView::default();
    assert_eq!(
        parked_screen(&mut view, &searches, None).trim(),
        "▸ Searched PRs"
    );
}

#[test]
fn ag_active_reads_and_committed_history_show_the_same_targets_and_counters() {
    use codex_shell_command::parse_command::parse_command;
    let read = |name: &str| vec!["cat".to_string(), name.to_string()];
    let command = read("README.md");
    let mut cell = new_active_exec_command(
        "0".into(),
        command.clone(),
        parse_command(&command),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    let mut view = TranscriptView::default();
    for i in 0..=10 {
        let id = i.to_string();
        if i > 0 {
            let command = read(&format!("file-{i}.md"));
            assert!(cell.add_call(
                id.clone(),
                command.clone(),
                parse_command(&command),
                CommandExecutionSource::Agent,
                None
            ));
            let pending = parked_screen(&mut view, &[], Some(&cell));
            if i == 10 {
                assert_eq!(pending.trim(), "▸ Read README.md, +9 more");
            }
        }
        assert!(cell.complete_call(&id, CommandOutput::new(0, "content".into()), Duration::ZERO));
    }
    let complete = parked_screen(&mut view, &[], Some(&cell));
    assert_eq!(complete.trim(), "▸ Read README.md, +10 more");
    assert_eq!(parked_screen(&mut view, &[Arc::new(cell)], None), complete);
}

#[test]
fn ag_ordinary_exit_codes_keep_the_lookup_target() {
    for (command, code, output, expected) in [
        (
            "gh pr checks 42",
            8,
            "test\tpending\t0\thttps://example.org",
            "Checked PR #42",
        ),
        (
            "which vhs ffmpeg ttyd",
            1,
            "/bin/vhs\n/bin/ffmpeg\nttyd not found",
            "Checked vhs, ffmpeg, ttyd",
        ),
        ("git diff --quiet", 1, "", "Compared files"),
        (
            "git show HEAD:missing",
            128,
            "fatal: missing path",
            "View missing at HEAD, 1 failed",
        ),
    ] {
        let mut cell = new_active_exec_command(
            "id".into(),
            vec!["zsh".into(), "-lc".into(), command.into()],
            Vec::new(),
            CommandExecutionSource::Agent,
            None,
            false,
        );
        assert!(cell.complete_call(
            "id",
            CommandOutput::new(code, output.into()),
            Duration::ZERO
        ));
        let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(cell)];
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        assert_eq!(
            text(&render(&mut view, &cells, 80, 6)).trim(),
            format!("▸ {expected}")
        );
    }
}

#[test]
fn ag_later_failure_keeps_the_visible_prefix_and_counts_once() {
    let mut cells = vec![command(
        "long",
        &format!("tool {}", "長い名前".repeat(24)),
        "",
    )];
    for i in 0..9 {
        cells.push(command(&i.to_string(), "cat other.txt", ""));
    }
    cells.push(failed("missing", "one"));
    for width in [48, 80, 120] {
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells[..10], true, None);
        let before = text(&render(&mut view, &cells[..10], width, 8));
        let prefix = before
            .trim_end()
            .strip_suffix(", +9 more")
            .expect("counter after the original command");
        view.sync_turn_details(&cells, true, None);
        let after = text(&render(&mut view, &cells, width, 8));
        assert_eq!(after.trim_end(), format!("{prefix}, +10 more, 1 failed"));
    }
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
        next.contains("Read runner.py at HEAD, +33 more")
            && next.contains("New message")
            && next.contains("Ran pwd"),
        "{next}"
    );
}

#[test]
fn ag_repeated_worktrees_keep_their_targets_and_count_hidden_commands() {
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
        mixed.contains("Created worktree rust-drain, Created branch example, +2 more"),
        "{mixed}"
    );
    let mut hidden = vec![
        command("tree", "git worktree add --detach /tmp/demo HEAD", ""),
        command("remove", "git worktree remove /tmp/demo", ""),
    ];
    hidden.extend([cells[1].clone(), cells[3].clone()]);
    let mut more = TranscriptView::default();
    more.sync_turn_details(&hidden, true, None);
    let screen = text(&render(&mut more, &hidden, 81, 16));
    assert!(screen.contains("+2 more"), "{screen}");
    cells.remove(3);
    cells.remove(1);
    for index in 0..24 {
        cells.push(command(&format!("other-{index}"), "git status", ""));
    }
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let closed = text(&render(&mut view, &cells, 80, 36));
    assert!(
        closed.contains("Created worktrees rust-drain and rust-transfer, +24 more"),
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
        .position(|s| s.contains("Created worktrees"))
        .unwrap();
    assert!(view.toggle_disclosure_at(&cells, 4, y as u16));
    let open = text(&render(&mut view, &cells, 90, 36));
    assert!(
        open.contains("▾ Created worktrees rust-drain and rust-transfer, +24 more")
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
        (1, "View one at HEAD, 1 failed"),
        (2, "View one at HEAD, Ran cargo fmt, 1 failed"),
        (
            3,
            "View one at HEAD, Ran cargo fmt, View two at HEAD, 2 failed",
        ),
        (
            4,
            "View one at HEAD, Ran cargo fmt and check, View two at HEAD, 2 failed",
        ),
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
        closed.contains("Ran cargo fmt and check, View one at HEAD, 1 failed"),
        "{closed}"
    );
    let row = closed
        .lines()
        .position(|s| s.contains("Ran cargo"))
        .unwrap() as u16;
    assert!(reverse.toggle_disclosure_at(&order, 4, row));
    let open = text(&render(&mut reverse, &order, 90, 15));
    assert!(
        open.find("▸ Ran cargo fmt").unwrap() < open.find("▸ View one at HEAD").unwrap(),
        "{open}"
    );
    assert!(
        open.find("▸ View one at HEAD").unwrap() < open.find("▸ Ran cargo check").unwrap(),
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
    let first = text(&render(&mut view, &cells[..2], 48, 14));
    assert!(first.contains("View one at HEAD, 1 failed"), "{first}");
    view.sync_turn_details(&cells[..3], true, None);
    view.sync_turn_details(&cells, true, None);
    let combined = text(&render(&mut view, &cells, 48, 14));
    assert!(
        combined.contains("View one at HEAD, +2 more, 2 failed"),
        "{combined}"
    );
    assert_eq!(
        first.lines().position(|s| s.contains("Previous answer")),
        combined.lines().position(|s| s.contains("Previous answer"))
    );
    let mut replay = TranscriptView::default();
    replay.sync_turn_details(&cells, true, None);
    assert_eq!(text(&render(&mut replay, &cells, 48, 14)), combined);
}

#[test]
fn ag_both_counters_grow_without_displacing_the_first_target() {
    let mut cells = vec![command("first", "cat ClusterStatePathService.java", "")];
    let mut view = TranscriptView::default();
    let mut first = Vec::new();
    for i in 0usize..=1000 {
        if i > 0 {
            cells.push(failed(&format!("bad-{i}"), "missing"));
        }
        if !matches!(i, 0 | 1 | 9 | 10 | 99 | 100 | 999 | 1000) {
            continue;
        }
        view.sync_turn_details(&cells, true, None);
        for (j, w) in [48, 80, 120].into_iter().enumerate() {
            let frame = text(&render(&mut view, &cells, w, 5));
            let heading = frame.trim_end();
            if i == 0 {
                assert!(heading.starts_with("    ▸ Read Cluste"), "{frame}");
                assert!(heading.ends_with(".java"), "{frame}");
                first.push(heading.to_owned());
            } else {
                let n = if i == 1000 {
                    "1k".to_owned()
                } else {
                    i.to_string()
                };
                let hidden = i.saturating_sub(if w == 120 { 2 } else { 0 });
                if hidden > 0 {
                    let hidden = if hidden == 1000 {
                        "1k".to_owned()
                    } else {
                        hidden.to_string()
                    };
                    assert!(heading.contains(&format!(", +{hidden} more")), "{heading}");
                }
                assert!(
                    heading.starts_with(&first[j]) && heading.ends_with(&format!(", {n} failed")),
                    "{frame}"
                );
            }
            assert_eq!(heading.lines().count(), 1);
        }
    }
}

#[test]
fn ag_rejected_and_interrupted_calls_are_separate_from_failure_totals() {
    let mut cells = vec![failed("bad", "missing")];
    for (id, status, exit) in [
        (
            "denied",
            codex_app_server_protocol::CommandExecutionStatus::Declined,
            1,
        ),
        (
            "stop",
            codex_app_server_protocol::CommandExecutionStatus::Failed,
            130,
        ),
    ] {
        let mut cell = new_active_exec_command(
            id.into(),
            vec!["pwd".into()],
            vec![],
            CommandExecutionSource::Agent,
            None,
            false,
        );
        assert!(cell.complete_call(
            id,
            CommandOutput::from_execution(status, Some(exit), CommandExecutionSource::Agent, None),
            Duration::ZERO
        ));
        cells.push(Arc::new(cell));
    }
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    assert_eq!(
        text(&render(&mut view, &cells, 100, 8)).trim(),
        "▸ View missing at HEAD, 1 rejected, 1 interrupted, 1 failed"
    );
}

#[test]
fn ag_mcp_failure_is_counted_once_and_keeps_its_tool_name() {
    let mut tool = crate::history_cell::McpToolCallCell::new(
        "call".into(),
        crate::history_cell::McpInvocation {
            server: "demo".into(),
            tool: "lookup".into(),
            arguments: None,
            environment_id: None,
        },
        false,
    );
    tool.complete(Duration::ZERO, Err("unavailable".into()));
    let cells: Vec<Arc<dyn HistoryCell>> = vec![command("pwd", "pwd", ""), Arc::new(tool)];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let frame = text(&render(&mut view, &cells, 100, 8));
    assert!(
        frame.contains("Ran pwd, Called demo.lookup, 1 failed"),
        "{frame}"
    );
}
