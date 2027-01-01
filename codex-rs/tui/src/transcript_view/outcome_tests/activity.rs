use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_failed_lookup_identifies_the_file_and_revision() {
    let mut cell = new_active_exec_command(
        "show".into(),
        vec![
            "git".into(),
            "show".into(),
            "HEAD:missing-demo-file.txt".into(),
        ],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    assert!(cell.complete_call(
        "show",
        CommandOutput::new(128, "fatal: missing path".into()),
        std::time::Duration::ZERO
    ));
    let cells: Vec<Arc<dyn HistoryCell>> =
        vec![command("fmt", "cargo fmt --check", ""), Arc::new(cell)];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = |view: &mut TranscriptView| strip_osc8(&text(&render(view, &cells, 112, 16)));
    for needle in [
        "▸ Ran cargo fmt, View missing-demo-file.txt at HEAD, 1 failed",
        "▸ View missing-demo-file.txt at HEAD",
    ] {
        let s = screen(&mut view);
        assert!(!s.contains("fatal:"), "{s}");
        let (y, line) = s
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(needle))
            .unwrap_or_else(|| panic!("{s}"));
        let x = line.chars().position(|ch| ch == '▸').unwrap();
        assert!(view.toggle_disclosure_at(&cells, x as u16, y as u16), "{s}");
    }
    let expanded = screen(&mut view);
    for item in [
        "git show HEAD:missing-demo-file.txt",
        "fatal: missing path",
        "Exit 128",
    ] {
        assert!(expanded.contains(item), "{expanded}");
    }
}

#[test]
fn ag_share_verbs_and_only_matching_targets() {
    for (first, second, expected) in [
        (
            "git log -1",
            "gh release list",
            "Viewed latest commit and releases",
        ),
        (
            "git log -1",
            "gh release list -R org/app",
            "Viewed latest local commit and releases for org/app",
        ),
        (
            "gh api repos/org/app/tags",
            "gh release list -R org/app",
            "Viewed tags and releases for org/app",
        ),
        (
            "gh issue list -R org/app",
            "gh pr list -R org/app",
            "Listed issues and pull requests for org/app",
        ),
        (
            "gh issue list -R org/app",
            "gh pr list -R org/lib",
            "Listed issues for org/app and pull requests for org/lib",
        ),
    ] {
        let cells = vec![
            in_dir("a", first, "/src", ""),
            in_dir("b", second, "/src", ""),
        ];
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        let screen = strip_osc8(&text(&render(&mut view, &cells, 112, 15)));
        assert!(
            screen.contains(expected) && !screen.contains("ran 1 tool"),
            "{screen}"
        );
    }
}

fn in_dir(id: &str, script: &str, dir: &str, result: &str) -> Arc<dyn HistoryCell> {
    let mut cell = new_active_exec_command(
        id.into(),
        vec!["zsh".into(), "-lc".into(), script.into()],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    let mut output = CommandOutput::new(0, result.into());
    output.activity.cwd = Some(dir.into());
    assert!(cell.complete_call(id, output, std::time::Duration::ZERO));
    Arc::new(cell)
}

#[test]
fn ag_count_inspections_individually_when_the_heading_shows_a_change() {
    let cells = vec![
        in_dir("check", "git diff --check", "/src", ""),
        in_dir("status", "git status", "/src", ""),
        in_dir("copy", "cp a b", "/src", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut view, &cells, 112, 15)));
    assert!(
        screen.contains("Checked unstaged whitespace, Checked src status, Copied a to b"),
        "{screen}"
    );
}

#[test]
fn ag_worktree_needs_a_matching_checkout() {
    for dir in ["/work/project", "/other/project"] {
        let cells = vec![
            in_dir(
                "tree",
                "git worktree add --detach ../project main",
                "/work/src",
                "Preparing worktree (detached HEAD abc1234)",
            ),
            in_dir("branch", "git branch topic HEAD", "/work/project", ""),
            in_dir(
                "switch",
                "git switch topic",
                dir,
                "Switched to branch 'topic'",
            ),
        ];
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        let screen = strip_osc8(&text(&render(&mut view, &cells, 112, 15)));
        assert_eq!(
            screen.contains("Created worktree project for new branch topic"),
            dir == "/work/project",
            "{screen}"
        );
    }
}

#[test]
fn ag_command_output_requires_an_independent_click() {
    let cells = vec![
        command("status", "git status --short", " M sample.rs"),
        command("switch", "git switch topic", "Switched to branch 'topic'"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = |view: &mut TranscriptView| strip_osc8(&text(&render(view, &cells, 110, 18)));
    let open = |view: &mut TranscriptView, needle: &str| {
        let s = screen(view);
        let y = s
            .lines()
            .position(|l| l.contains('▸') && l.contains(needle))
            .unwrap_or_else(|| panic!("{s}"));
        let x = s.lines().nth(y).unwrap().find('▸').unwrap();
        assert!(view.toggle_disclosure_at(&cells, x as u16, y as u16), "{s}");
    };
    open(&mut view, "Switched to branch");
    assert!(screen(&mut view).contains("▾ Checked working tree status, Switched to branch topic"));
    open(&mut view, "Checked working tree status");
    let s = screen(&mut view);
    assert!(
        s.contains("▸ git status --short") && !s.contains("sample.rs"),
        "{s}"
    );
    open(&mut view, "git status --short");
    assert!(screen(&mut view).contains("sample.rs"));
    open(&mut view, "Switched to branch");
    let s = screen(&mut view);
    assert!(
        s.contains("git switch topic") && !s.contains("▸ git switch") && !s.contains("'topic'"),
        "{s}"
    );
}

#[test]
fn ag_preserves_extra_output() {
    let label = "Switched to branch topic";
    assert!(command_results::redundant(
        label,
        "Switched to branch 'topic'\n"
    ));
    assert!(!command_results::redundant(
        label,
        "Switched to branch 'topic'\nwarning: local changes"
    ));
    assert!(!command_results::redundant(
        label,
        "Switched to branch 'other'"
    ));
}

#[test]
fn ag_checkout_keeps_the_visible_worktree_when_the_branch_is_hidden() {
    let cells = vec![
        in_dir(
            "add",
            "git worktree add --detach ../widgets HEAD",
            "/work/src",
            "",
        ),
        in_dir(
            "branch",
            "git branch demo/coverage HEAD",
            "/work/widgets",
            "",
        ),
        in_dir(
            "switch",
            "git switch demo/coverage",
            "/work/widgets",
            "Switched to branch 'demo/coverage'",
        ),
    ];
    for width in [48, 80] {
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells[..2], true, None);
        let before = strip_osc8(&text(&render(&mut view, &cells[..2], width, 8)));
        assert!(before.contains(", +1 more"), "{before}");
        view.sync_turn_details(&cells, true, None);
        let after = strip_osc8(&text(&render(&mut view, &cells, width, 8)));
        assert_eq!(after, before.replace("+1 more", "+2 more"));
        let wide = strip_osc8(&text(&render(&mut view, &cells, 120, 8)));
        assert!(
            wide.contains("Created worktree widgets for new branch demo/coverage"),
            "{wide}"
        );
        assert_eq!(
            strip_osc8(&text(&render(&mut view, &cells, width, 8))),
            after
        );
    }
}
