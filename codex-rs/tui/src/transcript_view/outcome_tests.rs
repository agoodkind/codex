use super::*;
use crate::exec_cell::CommandOutput;
use crate::exec_cell::new_active_exec_command;
use crate::terminal_hyperlinks::strip_osc8;
use codex_app_server_protocol::CommandExecutionSource;
use codex_protocol::models::MessagePhase;
use pretty_assertions::assert_eq;

fn heading_text(screen: &str) -> String {
    screen
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("/ ", "/")
}

fn command(id: &str, script: &str, result: &str) -> Arc<dyn HistoryCell> {
    let mut cell = new_active_exec_command(
        id.into(),
        vec!["zsh".into(), "-lc".into(), script.into()],
        Vec::new(),
        CommandExecutionSource::Agent,
        None,
        false,
    );
    assert!(cell.complete_call(
        id,
        CommandOutput::new(0, result.into()),
        std::time::Duration::ZERO
    ));
    Arc::new(cell)
}

#[test]
fn ag_created_pr_survives_turn_collapse_and_replay() {
    let url = "https://github.com/example/configs/pull/1624";
    let mut cells = vec![
        prompt("Open a pull request"),
        command("before", "git status", ""),
        command("create", "gh pr create --title example", url),
    ];
    let mut view = TranscriptView::default();
    let screen = strip_osc8(&parked_screen(&mut view, &cells, None));
    assert!(
        heading_text(&screen).contains("▸ Created PR #1624 in example/configs"),
        "{screen}"
    );
    cells.push(command(
        "fallback",
        "gh pr create",
        "Created pull request #17",
    ));
    cells.push(command("after", "gh pr view", url));
    cells.push(assistant_message("Done.", Some(MessagePhase::FinalAnswer)));
    cells.push(Arc::new(crate::history_cell::FinalMessageSeparator::new(
        Some(2),
        None,
    )));
    for mut chat in [view, TranscriptView::default()] {
        chat.sync_turn_details(&cells, true, None);
        let screen = strip_osc8(&turn_screen(&mut chat, &cells));
        assert!(
            screen.contains("Worked for") && !screen.contains("git status"),
            "{screen}"
        );
        assert_eq!(
            heading_text(&screen)
                .matches("Created PR #1624 in example/configs")
                .count(),
            1
        );
        assert!(screen.contains("Created PR #17"), "{screen}");
        let point = chat
            .area
            .positions()
            .find(|p| chat.link_at(p.x, p.y).as_deref() == Some(url))
            .expect("PR link");
        let event = |kind| MouseEvent {
            kind,
            column: point.x,
            row: point.y,
            modifiers: KeyModifiers::empty(),
        };
        chat.handle_mouse(event(MouseEventKind::Down(MouseButton::Left)), &cells);
        let action = chat.handle_mouse(event(MouseEventKind::Up(MouseButton::Left)), &cells);
        assert!(matches!(action, Some(ViewAction::OpenLink(destination)) if destination == url));
        assert!(turn_screen(&mut chat, &cells).contains("▸ Created"));
        assert!(chat.toggle_disclosure_at(&cells, 4, point.y));
        let opened = strip_osc8(&turn_screen(&mut chat, &cells));
        assert!(
            opened.contains("▾ Created") && opened.contains("gh pr create"),
            "{opened}"
        );
    }
}

#[test]
fn ag_git_outcomes_exclude_generic_command_counts() {
    let cells = vec![
        command("c", "git commit", "[main a1b2c3d] title"),
        command("p", "git push", " * [new branch] main -> fix/foo"),
        command("s", "git status", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = text(&render(&mut view, &cells, 90, 8));
    assert!(
        screen.contains("Committed a1b2c3 to main, pushed main to fix/foo, 1 tool"),
        "{screen}"
    );
}

#[test]
fn ag_pr_actions_link_the_correct_repository_in_mixed_groups() {
    let url = "https://github.com/example/codex/pull/16";
    let cells = vec![
        command(
            "merge",
            "gh pr merge 16",
            "Merged pull request example/codex#16",
        ),
        command("other", "cargo check", ""),
        Arc::new(crate::history_cell::new_web_search_call(
            "search".into(),
            "issue".into(),
            codex_app_server_protocol::WebSearchAction::Other,
        )),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&turn_screen(&mut view, &cells));
    assert!(
        screen
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("Merged PR example/codex#16, 2 tools"),
        "{screen}"
    );
    assert!(
        view.area
            .positions()
            .any(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
    );
}

#[test]
fn ag_wrapped_edit_keeps_the_link_and_expands_the_original_command() {
    let url = "https://github.com/example/widgets/pull/42";
    let cells = vec![
        command(
            "edit",
            "gh pr edit 42 -t new -b details --add-label bug",
            url,
        ),
        command("status", "git status", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    for width in [100, 38, 100] {
        let screen = strip_osc8(&text(&render(&mut view, &cells, width, 14)));
        let words = screen.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            words.contains("Updated the title and description of PR"),
            "{screen}"
        );
        assert!(words.contains("and added label bug, 1 tool"), "{screen}");
        let linked_columns = view
            .area
            .positions()
            .filter(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
            .count();
        assert_eq!(linked_columns, "example/widgets#42".len(), "{screen}");
        let link = view
            .area
            .positions()
            .find(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
            .expect("PR link");
        if width == 38 {
            assert!(view.toggle_disclosure_at(&cells, 4, link.y));
            assert!(text(&render(&mut view, &cells, width, 14)).contains("gh pr edit 42"));
            assert!(view.toggle_disclosure_at(&cells, 4, link.y));
        }
    }
}

#[test]
fn ag_named_tools_count_distinct_names_in_call_order() {
    let mut cells: Vec<Arc<dyn HistoryCell>> = Vec::new();
    for (name, expected) in [
        ("x", "x"),
        ("x", "Called x 2 times"),
        ("y", "Called x and y"),
        ("z", "Called x, y, and z"),
        ("a", "Called x, y, z, and 1 other tool"),
        ("b", "Called x, y, z, and 2 other tools"),
    ] {
        cells.push(Arc::new(
            crate::history_cell::PlainHistoryCell::new(Vec::new()).with_tool_label(name.into()),
        ));
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        let screen = turn_screen(&mut view, &cells);
        assert!(screen.contains(expected), "{screen}");
    }
}

#[test]
fn ag_merge_uses_the_matching_github_confirmation_on_replay() {
    let url = "https://github.com/acme/widgets/pull/42";
    let cells = vec![
        command("merge", "gh pr merge 42 -R acme/widgets --merge", ""),
        command(
            "view",
            "gh pr view 42 --json url,headRefName,baseRefName,state",
            &format!(
                r#"{{"url":"{url}","headRefName":"feature/login","baseRefName":"main","state":"MERGED"}}"#
            ),
        ),
        command("other", "gh pr merge 42 -R other/widgets --merge", ""),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut view, &cells, 120, 8)));
    assert!(
        screen.contains(
            "Merged feature/login into main (PR acme/widgets#42), viewed acme/widgets#42, 1 tool"
        ),
        "{screen}"
    );
    assert!(
        view.area
            .positions()
            .any(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
    );
}

#[test]
fn ag_stack_links_survive_collapse_resize_and_replay() {
    let first = "https://github.com/acme/widgets/pull/41";
    let second = "https://github.com/acme/widgets/pull/42";
    let mut cells = vec![
        prompt("Submit the stack"),
        command(
            "submit",
            "gh stack submit --auto",
            &format!("✓ Created PR #41 ({first}) for auth\n✓ Created PR #42 ({second}) for api"),
        ),
        command(
            "test",
            "cargo test -p widgets",
            "test result: ok. 18 passed; 0 failed; 0 ignored",
        ),
        command("build", "docker build -t web .", "Successfully tagged web"),
        command("other", "git status", ""),
    ];
    let mut live = TranscriptView::default();
    live.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut live, &cells, 120, 16)));
    assert!(
        screen.contains("Ran 18 tests in widgets (18 passed), built Docker image web, 1 tool"),
        "{screen}"
    );
    cells.push(assistant_message("Done.", Some(MessagePhase::FinalAnswer)));
    cells.push(Arc::new(crate::history_cell::FinalMessageSeparator::new(
        Some(2),
        None,
    )));
    for mut chat in [live, TranscriptView::default()] {
        chat.sync_turn_details(&cells, true, None);
        for width in [120, 36, 120] {
            let screen = strip_osc8(&text(&render(&mut chat, &cells, width, 20)));
            let words = heading_text(&screen);
            assert!(words.contains("Created PR #41 in acme/widgets from branch auth, created PR #42 in acme/widgets from branch api"),"{screen}");
            assert!(
                !screen.contains("Docker") && !screen.contains("18 tests"),
                "{screen}"
            );
            for url in [first, second] {
                let point = chat
                    .area
                    .positions()
                    .find(|p| chat.link_at(p.x, p.y).as_deref() == Some(url))
                    .expect("each PR has its own link");
                let event = |kind| MouseEvent {
                    kind,
                    column: point.x,
                    row: point.y,
                    modifiers: KeyModifiers::empty(),
                };
                chat.handle_mouse(event(MouseEventKind::Down(MouseButton::Left)), &cells);
                let action =
                    chat.handle_mouse(event(MouseEventKind::Up(MouseButton::Left)), &cells);
                assert!(
                    matches!(action,Some(ViewAction::OpenLink(destination)) if destination==url)
                );
            }
        }
        let point = chat
            .area
            .positions()
            .find(|p| chat.link_at(p.x, p.y).as_deref() == Some(first))
            .expect("first PR");
        assert!(chat.toggle_disclosure_at(&cells, 4, point.y));
        let opened = strip_osc8(&text(&render(&mut chat, &cells, 120, 20)));
        assert_eq!(
            opened.matches("gh stack submit --auto").count(),
            1,
            "{opened}"
        );
    }
}

#[test]
fn ag_pr_lookups_identify_each_review_once_without_guessing_pushes() {
    let cells = vec![
        command(
            "view",
            "gh pr view 323 --repo acme/widgets --json state,mergedAt",
            r#"{"mergedAt":null,"state":"OPEN"}"#,
        ),
        command(
            "checks",
            "gh pr view 323 -R acme/widgets --json statusCheckRollup --jq '.statusCheckRollup[]'",
            "",
        ),
        command(
            "push",
            "git -C src push --force-with-lease origin topic",
            "To github.com:acme/widgets.git\n + 2506259...e7dd8a2 topic -> topic (forced update)",
        ),
    ];
    let mut chat = TranscriptView::default();
    chat.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut chat, &cells, 120, 10)));
    assert!(
        screen.contains("Viewed acme/widgets#323, pushed topic to origin/topic, 1 tool"),
        "{screen}"
    );
    assert_eq!(screen.matches("#323").count(), 1);
    assert!(!screen.contains("ran 1 command"), "{screen}");
    assert!(
        chat.area
            .positions()
            .any(|p| chat.link_at(p.x, p.y).as_deref()
                == Some("https://github.com/acme/widgets/pull/323"))
    );
}

#[test]
fn ag_push_requires_an_unambiguous_open_head_in_this_turn() {
    for (repo, branch, state, extra, linked) in [
        ("fork/widgets", "topic", "OPEN", false, true),
        ("fork/widgets", "other", "OPEN", false, false),
        ("acme/widgets", "topic", "OPEN", false, false),
        ("fork/widgets", "topic", "MERGED", false, false),
        ("fork/widgets", "topic", "OPEN", true, false),
    ] {
        let view = |id: &str| {
            command(
                id,
                &format!("gh pr view {id} -R acme/widgets --json headRefName,headRepository,state"),
                &format!(
                    r#"{{"headRefName":"topic","headRepository":{{"nameWithOwner":"fork/widgets"}},"state":"{state}"}}"#
                ),
            )
        };
        let mut cells = vec![view("42")];
        if extra {
            cells.push(view("43"));
        }
        cells.push(assistant_message(
            "Updating the branch.",
            Some(MessagePhase::Commentary),
        ));
        cells.push(command(
            "push",
            "git push origin HEAD",
            &format!("To git@github.com:{repo}.git\n   abc1234..def5678 HEAD -> {branch}"),
        ));
        let mut chat = TranscriptView::default();
        chat.sync_turn_details(&cells, true, None);
        let screen = strip_osc8(&text(&render(&mut chat, &cells, 120, 10)));
        assert_eq!(
            screen.contains(&format!(
                "Pushed HEAD to origin/{branch} (PR acme/widgets#42)"
            )),
            linked,
            "{screen}"
        );
    }
}

#[test]
fn ag_github_ssh_push_without_username_links_the_matching_review() {
    let cells = vec![
        command(
            "view",
            "gh pr view 42 -R acme/widgets --json url,state,headRepository,headRefName",
            "{\"headRefName\":\"feature/login\",\"headRepository\":{\"nameWithOwner\":\"acme/widgets\"},\"state\":\"OPEN\",\"url\":\"https://github.com/acme/widgets/pull/42\"}\nhint: watch this pull request",
        ),
        command(
            "push",
            "git push --force-with-lease origin feature/login",
            "To github.com:acme/widgets.git\n + 4ca2d94cc...dffa578f1 feature/login -> feature/login (forced update)",
        ),
    ];
    let mut chat = TranscriptView::default();
    chat.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut chat, &cells, 140, 10)));
    assert!(
        screen.contains("pushed feature/login to origin/feature/login (PR acme/widgets#42)"),
        "{screen}"
    );
}

#[test]
fn ag_two_inline_results_count_remaining_calls_and_expand_all_details() {
    let mut cells = vec![
        command(
            "label",
            "gh pr edit 23 --add-label documentation",
            "https://github.com/acme/nug/pull/23",
        ),
        command(
            "checks",
            "gh pr checks 23 -R acme/nug --json bucket",
            r#"[{"bucket":"pass"},{"bucket":"pass"}]"#,
        ),
        command("run", "gh run view 12", "✓ main Checks · 12"),
    ];
    for i in 0..5 {
        cells.push(command(&format!("status-{i}"), "git status", ""));
    }
    let mut chat = TranscriptView::default();
    chat.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut chat, &cells, 120, 20)));
    assert!(
        screen.contains("Added label to acme/nug#23, checked acme/nug#23, 6 tools"),
        "{screen}"
    );
    assert!(
        !screen.contains("documentation") && !screen.contains("workflow"),
        "{screen}"
    );
    let point = chat
        .area
        .positions()
        .find(|p| chat.link_at(p.x, p.y).as_deref() == Some("https://github.com/acme/nug/pull/23"))
        .expect("linked review");
    assert!(chat.toggle_disclosure_at(&cells, 4, point.y));
    let expanded = heading_text(&strip_osc8(&text(&render(&mut chat, &cells, 120, 20))));
    assert!(expanded.contains("Added label documentation to PR acme/nug#23, checked PR acme/nug#23 (2 passed), workflow Checks completed successfully on branch main"),"{expanded}");
}

#[test]
fn ag_one_stack_command_does_not_count_as_extra_tools() {
    let cells = vec![command(
        "stack",
        "gh stack submit --auto",
        "Created PR #1 for api\nCreated PR #2 for cli\nCreated PR #3 for ui",
    )];
    let mut chat = TranscriptView::default();
    chat.sync_turn_details(&cells, true, None);
    let screen = strip_osc8(&text(&render(&mut chat, &cells, 120, 12)));
    assert!(
        screen.contains(
            "Created PR #1 from branch api, created PR #2 from branch cli, 1 more result"
        ),
        "{screen}"
    );
    assert!(!screen.contains("tool"), "{screen}");
}
