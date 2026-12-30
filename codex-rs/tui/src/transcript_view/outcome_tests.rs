use super::*;
use crate::exec_cell::CommandOutput;
use crate::exec_cell::new_active_exec_command;
use crate::terminal_hyperlinks::strip_osc8;
use codex_app_server_protocol::CommandExecutionSource;
use codex_protocol::models::MessagePhase;
use pretty_assertions::assert_eq;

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
        screen.contains("▸ Created PR example/configs#1624"),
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
        assert_eq!(screen.matches("Created PR example/configs#1624").count(), 1);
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
        screen.contains("Committed a1b2c3 to main, pushed main to fix/foo, ran 1 command"),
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
            .contains("Merged PR example/codex#16, called cargo and web search"),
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
        assert!(
            words.contains("and added label bug, ran 1 command"),
            "{screen}"
        );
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
        screen.contains("Merged feature/login into main (PR acme/widgets#42), ran 2 commands"),
        "{screen}"
    );
    assert!(
        view.area
            .positions()
            .any(|p| view.link_at(p.x, p.y).as_deref() == Some(url))
    );
}
