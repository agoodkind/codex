use super::*;
use codex_shell_command::parse_command::parse_command;
use pretty_assertions::assert_eq;
use ratatui::style::Color;
use std::time::Duration;

fn call(script: &str, exit: i32, output: &str) -> Arc<dyn HistoryCell> {
    let command = vec!["zsh".to_owned(), "-lc".to_owned(), script.to_owned()];
    let parsed = parse_command(&command);
    let mut cell = new_active_exec_command(
        script.into(),
        command,
        parsed,
        CommandExecutionSource::Agent,
        None,
        false,
    );
    assert!(cell.complete_call(
        script,
        CommandOutput::new(exit, output.to_owned()),
        Duration::ZERO
    ));
    Arc::new(cell)
}

#[test]
fn ag_expanded_successes_stay_in_place_when_a_directory_listing_fails() {
    let cells = [
        call("cat README.md", 0, "content"),
        call("pwd", 0, "/work"),
        call("ls ../hosts/vp6670", 1, "ls: no such directory"),
        call("cat release.json", 0, "{}"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&cells[..2], true, None);
    let closed = text(&render(&mut view, &cells[..2], 120, 14));
    let y = closed
        .lines()
        .position(|s| s.contains("Read README.md"))
        .unwrap() as u16;
    assert!(view.toggle_disclosure_at(&cells[..2], 4, y));
    let initial = render(&mut view, &cells[..2], 120, 14);
    let before = text(&initial);
    view.sync_turn_details(&cells, true, None);
    let after = render(&mut view, &cells, 120, 14);
    let screen = text(&after);
    assert!(
        screen
            .contains("▾ Read README.md and release.json, Ran pwd, List files in vp6670, 1 failed"),
        "{screen}"
    );
    for expected in ["▸ Read README.md", "▸ Ran pwd"] {
        let old = before.lines().find(|s| s.trim() == expected).unwrap();
        assert!(screen.lines().any(|s| s == old), "{screen}");
    }
    for width in [48, 80, 120] {
        let frame = render(&mut view, &cells, width, 14);
        let visible = text(&frame);
        for (action, red) in [
            ("Read README.md", false),
            ("Ran pwd", false),
            ("List files in vp6670", true),
            ("Read release.json", false),
        ] {
            let row = visible
                .lines()
                .position(|l| l.trim() == format!("▸ {action}"))
                .unwrap_or_else(|| panic!("{visible}"));
            assert_eq!(frame[(8, row as u16)].fg == Color::Red, red, "{visible}");
            if red {
                assert!(
                    !frame[(8, row as u16)]
                        .modifier
                        .contains(ratatui::style::Modifier::DIM),
                    "{visible}"
                );
            }
        }
    }
}

#[test]
fn ag_nonzero_search_is_not_colored_as_a_failure() {
    let calls = [
        call("rg missing src", 1, ""),
        call("ls missing-dir", 1, "missing directory"),
    ];
    let mut view = TranscriptView::default();
    view.sync_turn_details(&calls, true, None);
    let initial = text(&render(&mut view, &calls, 120, 16));
    let row = initial
        .lines()
        .position(|s| s.ends_with("1 failed"))
        .unwrap() as u16;
    assert!(view.toggle_disclosure_at(&calls, 4, row));
    let frame = render(&mut view, &calls, 120, 16);
    let body = text(&frame);
    let search = body
        .lines()
        .position(|l| l.trim() == "▸ Found no matches")
        .unwrap_or_else(|| panic!("{body}"));
    assert_ne!(frame[(8, search as u16)].fg, Color::Red);
    assert_eq!(frame[(8, search as u16 + 1)].fg, Color::Red);
}

#[test]
fn ag_mixed_groups_keep_the_target_on_first_and_later_errors() {
    for (script, exit, label) in [
        ("cat codex-rs/AGENTS.md", 1, "Read codex-rs/AGENTS.md"),
        (
            "ssh -o BatchMode=yes user@host 'qm list'",
            255,
            "List VMs on host",
        ),
        (
            "ssh -o ConnectTimeout=4 user@host 'kubectl get pods'",
            255,
            "Connect to host",
        ),
        (
            "cargo build -p codex-cli --bin codex > build.log 2>&1",
            101,
            "Build codex-cli",
        ),
        ("make -C fieldtest test", 2, "Run make test in fieldtest"),
        (
            "rg -n 'address|hostname|ipv6' ../hosts/vp6670/*.tf",
            2,
            "Search for address|hostname|ipv6 in vp6670",
        ),
        ("odd-tool --arg example", 1, "odd-tool --arg example"),
    ] {
        let cells = [
            call(script, exit, "error details"),
            call("cat AGENTS.md", 0, "ok"),
        ];
        let mut view = TranscriptView::default();
        view.sync_turn_details(&cells, true, None);
        let closed = text(&render(&mut view, &cells, 120, 12));
        let y = closed.lines().position(|s| s.contains("1 failed")).unwrap();
        assert!(view.toggle_disclosure_at(&cells, 4, y as u16));
        let frame = render(&mut view, &cells, 120, 12);
        let body = text(&frame);
        let position = body
            .lines()
            .position(|s| s.trim() == format!("▸ {label}"))
            .unwrap_or_else(|| panic!("{script}: {body}"));
        assert_eq!(frame[(8, position as u16)].fg, Color::Red, "{body}");
        assert!(view.toggle_disclosure_at(&cells, 6, position as u16));
        let details = text(&render(&mut view, &cells, 120, 15));
        for expected in [script, "error details", &format!("Exit {exit}")] {
            assert!(details.contains(expected), "{details}");
        }
    }
}
