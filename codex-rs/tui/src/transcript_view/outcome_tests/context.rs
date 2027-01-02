use super::*;
use codex_shell_command::parse_command::parse_command;
use codex_utils_path_uri::LegacyAppPathString;
use pretty_assertions::assert_eq;

fn run(script: &str, cwd: &str, output: &str) -> Arc<dyn HistoryCell> {
    let args = vec!["zsh".to_owned(), "-lc".to_owned(), script.to_owned()];
    let parsed = parse_command(&args);
    let mut cell = new_active_exec_command(
        script.into(),
        args,
        parsed,
        CommandExecutionSource::Agent,
        None,
        false,
    );
    let mut result = CommandOutput::new(0, output.to_owned());
    result.activity.cwd = Some(cwd.into());
    assert!(cell.complete_call(script, result, std::time::Duration::ZERO));
    Arc::new(cell)
}

fn summary(cells: &[Arc<dyn HistoryCell>]) -> String {
    let mut view = TranscriptView::default();
    view.sync_turn_details(cells, true, None);
    strip_osc8(&text(&render(&mut view, cells, 160, 12)))
        .trim()
        .to_owned()
}

#[test]
fn ag_ripgrep_rebuilds_grouped_headings_and_keeps_command_details() {
    let calls = || {
        [
            run("rg 'foo|bar' src", "/app", "foo"),
            run("rg baz src", "/app", "baz"),
        ]
    };
    let cells = calls();
    assert_eq!(summary(&cells), "▸ Searched src for foo or bar and baz");
    assert_eq!(summary(&calls()), summary(&cells));
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let narrow = text(&render(&mut view, &cells, 32, 8));
    assert!(narrow.contains("+1 more"), "{narrow}");
    let wide = text(&render(&mut view, &cells, 80, 8));
    let row = wide
        .lines()
        .position(|line| line.contains("Searched src"))
        .unwrap() as u16;
    assert!(view.toggle_disclosure_at(&cells, 4, row));
    let expanded = text(&render(&mut view, &cells, 80, 12));
    assert!(expanded.contains("▸ Searched src for baz"), "{expanded}");
}

#[test]
fn ag_finish_prioritizes_the_merge_and_links_each_command() {
    let url = "https://github.com/org/app/pull/1750";
    let mut cells = vec![
        run("cat README.md", "/app", ""),
        run("gh pr view 1750 --json url", "/app", url),
        run("git status", "/app", ""),
        run(
            "gh stack merge 1750 --yes",
            "/app",
            "Merged #1750 into main",
        ),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    assert!(text(&render(&mut view, &cells, 80, 14)).contains("▸ Read README.md"));
    cells.push(assistant_message("Done.", Some(MessagePhase::FinalAnswer)));
    view.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut view, &cells, 120, 14)));
    let heading = "Viewed and merged PR #1750 into main, Checked app status, Read README.md";
    assert!(screen.contains(heading), "{screen}");
    let point = view
        .area
        .positions()
        .find(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
        .unwrap();
    assert!(view.toggle_disclosure_at(&cells, 4, point.y));
    for width in [120, 48, 80] {
        let screen = strip_osc8(&text(&render(&mut view, &cells, width, 14)));
        assert!(screen.contains("▾ Viewed and merged PR #1750"), "{screen}");
        assert!(screen.find("▸ Viewed PR").unwrap() < screen.find("▸ Merged PR").unwrap());
        assert_eq!(
            view.area
                .positions()
                .filter(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
                .count(),
            15,
            "{screen}"
        );
    }
}

#[test]
fn ag_finish_keeps_distinct_repositories_and_counts_grouped_calls() {
    let mut cells = vec![
        run("gh pr view 42 -R org/api", "/app", ""),
        run(
            "gh stack merge 42 --yes -R org/web",
            "/app",
            "Merged #42 into main",
        ),
        run("git branch feature", "/app", ""),
        run("git switch feature", "/app", "Switched to branch 'feature'"),
    ];
    cells.push(assistant_message("Done.", Some(MessagePhase::FinalAnswer)));
    let screen = summary(&cells);
    assert!(
        screen.contains(
            "Merged PR org/web#42 into main, Created and switched to branch feature, Viewed PR #42"
        ),
        "{screen}"
    );
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let narrow = strip_osc8(&text(&render(&mut view, &cells, 48, 14)));
    assert!(narrow.contains(", +3 more"), "{narrow}");
}

#[test]
fn ag_finish_joins_only_matching_packages_and_worktrees() {
    let screen = summary(&[
        run("cargo build -p demo", "/app", "Finished dev profile"),
        run(
            "git worktree add --detach api",
            "/app",
            "Preparing worktree (detached HEAD aabbcc)",
        ),
        run(
            "cargo test -p demo",
            "/app",
            "test result: ok. 2 passed; 0 failed; 0 ignored",
        ),
        run("git worktree remove api", "/app", ""),
        assistant_message("Done.", Some(MessagePhase::FinalAnswer)),
    ]);
    assert!(
        screen.contains("Created and removed worktree api, Built and tested demo"),
        "{screen}"
    );
}

#[test]
fn ag_finished_heading_keeps_each_link_and_counts_each_underlying_command() {
    let cells = [
        run("gh pr view 8 -R org/api", "/app", ""),
        run("gh pr view 8 -R org/web", "/app", ""),
        run(
            "gh pr checks 8 -R org/api --json state",
            "/app",
            r#"[{"state":"SUCCESS"}]"#,
        ),
        run(
            "gh stack merge 8 --yes -R org/web",
            "/app",
            "Merged #8 into main",
        ),
        run("git add src", "/app", ""),
        run("git commit -m change", "/app", "[main 1a2b3c4] change"),
        assistant_message("Done.", Some(MessagePhase::FinalAnswer)),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let narrow = strip_osc8(&text(&render(&mut view, &cells, 48, 12)));
    assert!(
        narrow.contains("Viewed and merged PR #8 into main, +4 more"),
        "{narrow}"
    );
    let wide = strip_osc8(&text(&render(&mut view, &cells, 140, 12)));
    assert!(wide.contains("Viewed and checked PR #8"), "{wide}");
    for repo in ["api", "web"] {
        let url = format!("https://github.com/org/{repo}/pull/8");
        assert_eq!(
            view.area
                .positions()
                .filter(|p| view.link_at(p.x, p.y).as_deref() == Some(&url))
                .count(),
            2
        );
    }
}

#[test]
fn ag_review_reads_share_only_a_confirmed_target() {
    let url = "https://github.com/org/app/pull/42";
    let calls = vec![
        run("gh pr view 42 --json url", "/app", url),
        run("gh api repos/org/app/pulls/42 --jq .body_html", "/app", ""),
        run("gh pr diff 42", "/app", ""),
        run("gh api repos/org/app/pulls/42/files", "/app", ""),
        run("gh pr view 42", "/app", url),
    ];
    assert_eq!(summary(&calls), "▸ Viewed PR #42, description, diff, files");
    assert_eq!(
        summary(&[
            run("gh pr view 42 -R org/app", "/app", ""),
            run("gh pr view 42 -R org/lib", "/app", ""),
            run("gh api repos/org/lib/pulls/42/reviews", "/app", ""),
            run("gh pr diff 42", "/other", ""),
        ]),
        "▸ Viewed PR #42, org/lib#42, reviews, Diffed PR #42"
    );
}

#[test]
fn ag_adjacent_checks_keep_the_first_target_at_narrow_widths() {
    let cells = [
        run("date +%T", "/project", ""),
        run("git diff --check origin/main...HEAD", "/project", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    assert_eq!(
        text(&render(&mut view, &cells, 48, 8)).trim(),
        "▸ Checked local time, +1 more"
    );
    assert_eq!(
        summary(&cells),
        "▸ Checked local time, Checked whitespace in origin/main...HEAD"
    );
}

#[test]
fn ag_group_across_intervening_commands_without_reordering_details() {
    let calls = [
        run("cat a.rs", "/app", ""),
        run("git status", "/app", ""),
        run("cat b.rs", "/app", ""),
        run("date +%T", "/app", ""),
        run("gh api repos/org/app/tags", "/app", ""),
        run("date -u +%T", "/app", ""),
        run("gh release list -R org/app", "/app", ""),
    ];
    assert_eq!(
        summary(&calls),
        "▸ Read a.rs and b.rs, Checked app status, Checked local time and UTC time, Viewed tags and releases for org/app"
    );
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    let before = text(&render(&mut view, &calls, 160, 24));
    let y = before
        .lines()
        .position(|line| line.contains("Read a.rs"))
        .unwrap();
    assert!(view.toggle_disclosure_at(&calls, 4, y as u16));
    let expanded = text(&render(&mut view, &calls, 160, 24));
    let status = expanded.find("Checked working tree status").unwrap();
    assert!(
        expanded.find("Read a.rs").unwrap() < status
            && status < expanded.find("Read b.rs").unwrap(),
        "{expanded}"
    );
}

#[test]
fn ag_group_pr_numbers_before_details_and_keep_each_link() {
    let calls = [
        run("gh pr view 285 -R org/app", "/app", ""),
        run("gh api repos/org/app/pulls/285/reviews", "/app", ""),
        run("gh api repos/org/app/pulls/285/comments", "/app", ""),
        run("gh api repos/org/app/pulls/285/commits", "/app", ""),
        run("gh pr view 284 -R org/app", "/app", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    let line = strip_osc8(&text(&render(&mut view, &calls, 120, 12)));
    assert_eq!(
        line.trim(),
        "▸ Viewed PR #285, #284, reviews, comments, and commits"
    );
    for number in [285, 284] {
        let url = format!("https://github.com/org/app/pull/{number}");
        let linked = view
            .area
            .positions()
            .filter(|p| view.link_at(p.x, p.y).as_deref() == Some(&url))
            .count();
        assert_eq!(linked, 4);
    }
    assert_eq!(
        strip_osc8(&text(&render(&mut view, &calls, 48, 12))).trim(),
        "▸ Viewed PR #285, +4 more"
    );
}

#[test]
fn ag_narrow_read_list_keeps_both_names_before_counting() {
    let calls = [
        run("cat one.rs", "/app", ""),
        run("cat two.rs", "/app", ""),
        run("cat three.rs", "/app", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    assert_eq!(
        text(&render(&mut view, &calls, 48, 8)).trim(),
        "▸ Read one.rs, two.rs, +1 more"
    );
}

#[test]
fn ag_group_by_tool_and_context() {
    for (first, second, expected) in [
        ("cargo test", "cargo build", "Ran cargo test and build"),
        ("cargo test", "go test", "Ran cargo test, Ran go test"),
        (
            "cat src/lib.rs",
            "cat tests/lib.rs",
            "Read src/lib.rs and tests/lib.rs",
        ),
        (
            "git branch alpha",
            "git branch beta",
            "Created branches alpha and beta",
        ),
        ("cmp a b", "cmp c d", "Compared a with b and c with d"),
        ("ls src", "ls docs", "Listed src and docs"),
        (
            "rg first src",
            "rg second src",
            "Searched src for first and second",
        ),
    ] {
        assert_eq!(
            summary(&[run(first, "/app", ""), run(second, "/app", "")]),
            format!("▸ {expected}"),
            "{first}"
        );
    }
    assert_eq!(
        summary(&[run("cat a", "/one", ""), run("cat b", "/two", "")]),
        "▸ Read a, Read b"
    );
}

#[test]
fn ag_later_status_can_compact_an_earlier_list() {
    let calls = [
        run("gh pr list", "/configs", "[]"),
        run("cat enrollments.json", "/configs", ""),
        run("cat README.md", "/configs", ""),
        run("cat wiring.tf", "/configs", ""),
        run("git status -sb", "/configs", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    assert_eq!(
        text(&render(&mut view, &calls, 120, 10)).trim(),
        "▸ Listed pull requests, Read enrollments.json, README.md, wiring.tf, Checked configs status"
    );
    assert_eq!(
        text(&render(&mut view, &calls, 160, 10)).trim(),
        "▸ Listed pull requests, Read enrollments.json, README.md, and wiring.tf, Checked configs status"
    );
}

#[test]
fn ag_matching_basenames_distinguish_both_files_at_each_width() {
    let calls = [
        run("cat codex-rs/tui/assets/push-reviews.graphql", "/repo", ""),
        run(
            "cat codex-rs/push-links/src/push-reviews.graphql",
            "/repo",
            "",
        ),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    for (width, expected) in [
        (
            120,
            "▸ Read assets/push-reviews.graphql and src/push-reviews.graphql",
        ),
        (80, "▸ Read push-reviews.graphql (assets, src)"),
        (48, "▸ Read push-r…graphql, +1 more"),
    ] {
        assert_eq!(text(&render(&mut view, &calls, width, 10)).trim(), expected);
    }
    let nested = [
        run("cat codex-rs/one/src/lib.rs", "/repo", ""),
        run("cat codex-rs/two/src/lib.rs", "/repo", ""),
        run("cat vendor/two/src/lib.rs", "/repo", ""),
    ];
    assert_eq!(
        summary(&nested),
        "▸ Read one/src/lib.rs, codex-rs/two/src/lib.rs, and vendor/two/src/lib.rs"
    );
}

#[test]
fn ag_repeated_program_keeps_its_name_and_count() {
    let calls = [
        run("cargo clippy -p a", "/repo", ""),
        run("cargo clippy -p b", "/repo", ""),
        run("git diff --check", "/repo", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    assert_eq!(
        text(&render(&mut view, &calls, 48, 10)).trim(),
        "▸ Ran cargo clippy ×2, +1 more"
    );
    assert_eq!(
        summary(&calls),
        "▸ Ran cargo clippy ×2, Checked unstaged whitespace"
    );
}

#[test]
fn ag_activity_keeps_the_literal_scope() {
    for (script, expected) in [
        ("ls -A ../..", "Listed project"),
        ("ls -lh a.png b.mp4 c.png", "Listed a.png and 2 other paths"),
        ("date +\"%H:%M:%S\"", "Checked local time"),
        ("date -u +%F", "Checked UTC date"),
        ("date -r 123", "Ran date -r 123"),
        (
            "curl -fsSL -o first.png https://example.org/a -o next.png https://example.org/b",
            "Downloaded first.png and 1 other file",
        ),
        (
            "cmp first.png second.png",
            "Compared first.png with second.png",
        ),
        (
            "git diff --check origin/main...HEAD",
            "Checked whitespace in origin/main...HEAD",
        ),
        (
            "git diff --cached --check -- src/lib.rs",
            "Checked staged whitespace in src/lib.rs",
        ),
        (
            "git ls-tree -r HEAD -- a.rs b.rs",
            "Checked 2 paths at HEAD",
        ),
    ] {
        assert_eq!(
            summary(&[run(script, "/work/project/src/lib", "")]),
            format!("▸ {expected}"),
            "{script}"
        );
    }
}

#[test]
fn ag_image_summary_identifies_the_frame() {
    let path = std::path::Path::new("/tmp/clip.png");
    let image = crate::history_cell::new_view_image_tool_call(
        "view".into(),
        LegacyAppPathString::from_path(path),
        None,
    );
    let second = crate::history_cell::new_view_image_tool_call(
        "view-2".into(),
        LegacyAppPathString::from_path(std::path::Path::new("/tmp/next.png")),
        None,
    );
    assert_eq!(
        summary(&[
            run("ffmpeg -ss 3 -i clip.mp4 -frames:v 1 clip.png", "/tmp", ""),
            Arc::new(image),
            Arc::new(second)
        ]),
        "▸ Extracted clip.mp4 frame at 3s, Viewed clip.png and next.png"
    );
}
