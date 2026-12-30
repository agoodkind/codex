use super::*;
use codex_terminal_detection::Multiplexer;
use codex_terminal_detection::TerminalName;
use pretty_assertions::assert_eq;

#[test]
fn ag_terminal_launch_uses_the_source_and_keeps_paths_intact() {
    let cwd = Path::new("/work folders/release");
    let exe = Path::new("/custom apps/codex");
    for (name, mux, program, selector) in [
        (TerminalName::Rex, None, "rex", "block:origin"),
        (TerminalName::WezTerm, None, "wezterm", "12"),
        (TerminalName::Kitty, None, "kitten", "window_id:42"),
        (
            TerminalName::Rex,
            Some(Multiplexer::Tmux { version: None }),
            "tmux",
            "$8:",
        ),
        (
            TerminalName::Rex,
            Some(Multiplexer::Zellij { version: None }),
            "zellij",
            "project",
        ),
    ] {
        let mut info = codex_terminal_detection::terminal_info();
        info.multiplexer = mux;
        info.name = name;
        let launch = launcher::plan(
            info,
            |key| {
                Some(
                    match key {
                        "REX_BLOCK" => "block:origin",
                        "WEZTERM_PANE" => "12",
                        "KITTY_WINDOW_ID" => "42",
                        "TMUX" => "/tmp/socket,555,8",
                        "ZELLIJ_SESSION_NAME" => "project",
                        _ => return None,
                    }
                    .to_string(),
                )
            },
            cwd,
            exe,
            "saved-id",
            true,
        )
        .unwrap()
        .unwrap();
        let command = launch.command.as_std();
        assert_eq!(command.get_program(), std::ffi::OsStr::new(program));
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert!(args.contains(&selector));
        assert!(args.ends_with(&[
            "/custom apps/codex",
            "resume",
            "--no-daemon",
            "-C",
            "/work folders/release",
            "saved-id"
        ]));
    }
}

#[test]
fn ag_unknown_terminal_stays_in_place() {
    let mut info = codex_terminal_detection::terminal_info();
    info.multiplexer = None;
    info.name = TerminalName::Unknown;
    assert!(
        launcher::plan(
            info,
            |_| None,
            Path::new("."),
            Path::new("codex"),
            "id",
            false
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn ag_only_the_requested_session_confirms_startup() {
    let home = tempfile::tempdir().unwrap();
    let id = ThreadId::new();
    let signal = Signal(directory(home.path(), id));
    std::fs::create_dir(&signal.0).unwrap();
    acknowledge(home.path(), ThreadId::new());
    let ready = signal.0.join("ready");
    assert!(!ready.exists());
    acknowledge(home.path(), id);
    assert!(ready.exists());
    drop(signal);
    assert!(!ready.exists());
}

#[tokio::test(start_paused = true)]
async fn ag_failed_launcher_and_missing_confirmation_have_distinct_outcomes() {
    let home = tempfile::tempdir().unwrap();
    let path = directory(home.path(), ThreadId::new());
    std::fs::create_dir(&path).unwrap();
    let mut request = Request {
        launch: launcher::Launch {
            command: tokio::process::Command::new(home.path().join("missing-terminal")),
            label: "Example terminal",
        },
        signal: Signal(path.clone()),
    };
    assert!(matches!(
        request.launch().await,
        Err(LaunchError::Rejected(_))
    ));
    let confirmation = tokio::spawn(request.confirm());
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_secs(31)).await;
    let error = confirmation.await.unwrap().unwrap_err();
    assert!(error.contains("could not confirm"));
    assert!(!path.exists());
}
