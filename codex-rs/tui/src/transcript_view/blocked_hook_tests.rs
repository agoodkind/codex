use super::HistoryRenderMode;
use super::TranscriptView;
use super::render;
use super::text;
use crate::history_cell::HistoryCell;
use crate::history_cell::new_completed_hook_cell;
use crate::test_support::PathBufExt;
use crate::test_support::test_path_buf;
use codex_app_server_protocol::HookEventName;
use codex_app_server_protocol::HookOutputEntry;
use codex_app_server_protocol::HookOutputEntryKind;
use codex_app_server_protocol::HookRunStatus;
use codex_app_server_protocol::HookRunSummary;
use pretty_assertions::assert_eq;
use ratatui::style::Color;
use ratatui::style::Modifier;
use std::sync::Arc;

fn hook(status: HookRunStatus, message: &str) -> HookRunSummary {
    HookRunSummary {
        id: "policy".into(),
        event_name: HookEventName::PreToolUse,
        handler_type: codex_app_server_protocol::HookHandlerType::Command,
        execution_mode: codex_app_server_protocol::HookExecutionMode::Sync,
        scope: codex_app_server_protocol::HookScope::Turn,
        source_path: test_path_buf("/tmp/hooks.json").abs().into(),
        source: codex_app_server_protocol::HookSource::User,
        display_order: 0,
        status,
        status_message: None,
        blocked_command: None,
        started_at: 1,
        completed_at: Some(2),
        duration_ms: Some(1),
        entries: vec![
            HookOutputEntry {
                kind: HookOutputEntryKind::Context,
                text: "model context".into(),
            },
            HookOutputEntry {
                kind: HookOutputEntryKind::Feedback,
                text: message.into(),
            },
        ],
    }
}

#[test]
fn ag_blocked_hook_collapses_to_one_red_row_and_expands_in_place() {
    let message = "Command requires approval\nReview the destination before copying files.";
    let mut run = hook(HookRunStatus::Blocked, message);
    let command = "echo 'hello'\necho world";
    run.blocked_command = Some(command.into());
    run.entries.insert(
        1,
        HookOutputEntry {
            kind: HookOutputEntryKind::Warning,
            text: format!("\x1b[32m{message}\x1b[0m"),
        },
    );
    let mut started = run.clone();
    started.blocked_command = None;
    started.status = HookRunStatus::Running;
    started.entries.clear();
    let mut hooks = crate::history_cell::new_active_hook_cell(started);
    assert!(hooks.complete_run(run));
    let mut cells: Vec<Arc<dyn HistoryCell>> =
        vec![Arc::new(hooks.take_completed_persistent_runs().unwrap())];
    for id in ["hello", "world"] {
        let mut command = crate::exec_cell::new_active_exec_command(
            id.into(),
            vec!["echo".into(), id.into()],
            Vec::new(),
            codex_app_server_protocol::CommandExecutionSource::Agent,
            /*interaction_input*/ None,
            /*animations_enabled*/ false,
        );
        command.complete_call(
            id,
            crate::exec_cell::CommandOutput::new(/*exit_code*/ 0, "ok".into()),
            std::time::Duration::ZERO,
        );
        cells.push(Arc::new(command));
    }

    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells, /*enabled*/ true, /*active*/ None);
    let screen = render(&mut view, &cells, /*width*/ 66, /*height*/ 12);
    let collapsed = text(&screen);
    let label = "▸ Command requires approval";
    assert_eq!(
        collapsed
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [label, "▸ Ran 2 commands"]
    );
    let row = collapsed
        .lines()
        .position(|line| line.contains(label))
        .unwrap() as u16;
    for x in 4..4 + label.chars().count() as u16 {
        assert_eq!(screen[(x, row)].fg, Color::Red);
    }
    let success = collapsed
        .lines()
        .position(|line| line.contains("Ran 2"))
        .unwrap() as u16;
    assert!(screen[(4, success)].modifier.contains(Modifier::DIM));
    assert_ne!(screen[(4, success)].fg, Color::Red);

    assert!(view.toggle_disclosure_at(&cells, /*column*/ 4, row));
    let open = render(&mut view, &cells, /*width*/ 66, /*height*/ 12);
    let expanded = text(&open);
    assert!(expanded.contains("▾ Command requires approval"));
    assert!(
        expanded.contains("    │   $ echo 'hello'\n    │     echo world"),
        "{expanded}"
    );
    assert_eq!(expanded.matches("Review the destination").count(), 2);
    assert!(!expanded.contains("model context"));
    assert!(expanded.contains("Blocked by hook"));
    let next = expanded
        .lines()
        .position(|line| line.contains("▸ Ran 2 commands"))
        .unwrap() as u16;
    for y in row + 1..next {
        for x in open.area.left()..open.area.right() {
            let cell = &open[(x, y)];
            if !cell.symbol().trim().is_empty() {
                assert_eq!(cell.fg, Color::Red, "column {x}, row {y}: {expanded}");
            }
        }
    }
    assert_ne!(open[(4, next)].fg, Color::Red);
    assert!(view.toggle_disclosure_at(&cells, /*column*/ 4, row));
    assert_eq!(
        text(&render(
            &mut view, &cells, /*width*/ 66, /*height*/ 12
        )),
        collapsed
    );

    view.set_presentation(/*detailed*/ true, HistoryRenderMode::Rich);
    let transcript = text(&render(
        &mut view, &cells, /*width*/ 66, /*height*/ 20,
    ));
    assert_eq!(transcript.matches("Review the destination").count(), 2);
    assert!(transcript.contains("$ echo 'hello'"));
    assert!(!transcript.contains("model context"));
}

#[test]
fn ag_only_blocked_hooks_collapse_on_replay() {
    for status in [
        HookRunStatus::Blocked,
        HookRunStatus::Failed,
        HookRunStatus::Stopped,
    ] {
        let run = hook(status, "\n\x1b[32mPolicy check\x1b[0m\nDiagnostic details");
        let cells: Vec<Arc<dyn HistoryCell>> = vec![Arc::new(new_completed_hook_cell(run))];
        let mut view = TranscriptView::default();
        let screen = text(&render(
            &mut view, &cells, /*width*/ 40, /*height*/ 8,
        ));
        if status == HookRunStatus::Blocked {
            assert_eq!(screen.trim(), "▸ Policy check");
        } else {
            assert!(screen.contains("Diagnostic details"));
        }
    }
}
