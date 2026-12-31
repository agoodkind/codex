use codex_terminal_detection::Multiplexer;
use codex_terminal_detection::TerminalInfo;
use codex_terminal_detection::TerminalName;
use std::ffi::OsString;
use std::path::Path;
use tokio::process::Command;

pub(super) struct Launch {
    pub(super) command: Command,
    pub(super) label: &'static str,
}

pub(super) fn plan(
    terminal: TerminalInfo,
    env: impl Fn(&str) -> Option<String>,
    cwd: &Path,
    exe: &Path,
    id: &str,
    embedded: bool,
) -> Result<Option<Launch>, String> {
    let required = |key| {
        env(key)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Missing {key}"))
    };
    let mut args = Vec::<OsString>::new();
    if cfg!(unix)
        && let Some(home) = env("CODEX_HOME")
    {
        args.push("/usr/bin/env".into());
        args.push(format!("CODEX_HOME={home}").into());
    }
    args.push(exe.into());
    args.push("resume".into());
    if embedded {
        args.push("--no-daemon".into());
    }
    args.push("-C".into());
    args.push(cwd.into());
    args.push(id.into());

    let (mut command, label) = match terminal.multiplexer {
        Some(Multiplexer::Tmux { .. }) => {
            let mut cmd = Command::new("tmux");
            // TMUX ends with the server PID and numeric session ID.
            let tmux = required("TMUX")?;
            let session = tmux
                .rsplit_once(',')
                .and_then(|(_, id)| id.parse::<u64>().ok())
                .ok_or("Cannot identify the tmux session")?;
            cmd.args(["new-window", "-t", &format!("${session}:"), "-c"])
                .arg(cwd);
            (cmd, "tmux")
        }
        Some(Multiplexer::Zellij { .. }) => {
            let mut cmd = Command::new("zellij");
            cmd.args([
                "--session",
                &required("ZELLIJ_SESSION_NAME")?,
                "action",
                "new-tab",
                "--cwd",
            ])
            .arg(cwd)
            .arg("--");
            (cmd, "Zellij")
        }
        None => {
            if env("SSH_CONNECTION").is_some() || env("SSH_TTY").is_some() {
                return Ok(None);
            }
            match terminal.name {
                TerminalName::Rex => {
                    let mut cmd = Command::new("rex");
                    cmd.args(["run", "-s", &required("REX_BLOCK")?, "--shell=none", "-c"])
                        .arg(cwd)
                        .arg("--");
                    (cmd, "Rex")
                }
                TerminalName::WezTerm => {
                    let mut cmd = Command::new("wezterm");
                    cmd.args([
                        "cli",
                        "spawn",
                        "--pane-id",
                        &required("WEZTERM_PANE")?,
                        "--cwd",
                    ])
                    .arg(cwd)
                    .arg("--");
                    (cmd, "WezTerm")
                }
                TerminalName::Kitty => {
                    let id = required("KITTY_WINDOW_ID")?
                        .parse::<u64>()
                        .map_err(|_| "Invalid kitty window ID")?;
                    let mut cmd = Command::new("kitten");
                    cmd.args([
                        "@",
                        "launch",
                        "--type=tab",
                        "--match",
                        &format!("window_id:{id}"),
                        "--cwd",
                    ])
                    .arg(cwd)
                    .arg("--");
                    (cmd, "kitty")
                }
                TerminalName::WindowsTerminal if cfg!(windows) => {
                    // wt -w 0 targets the last active window, which can change while a reply runs.
                    if args.iter().any(|arg| arg.to_string_lossy().contains(';')) {
                        return Ok(None);
                    }
                    let mut cmd = Command::new("wt.exe");
                    cmd.args(["-w", "new", "new-tab", "-d"]).arg(cwd);
                    (cmd, "Windows Terminal")
                }
                #[cfg(target_os = "macos")]
                TerminalName::Ghostty | TerminalName::AppleTerminal | TerminalName::Iterm2 => {
                    return apple(terminal.name, env, &args).map(Some);
                }
                _ => return Ok(None),
            }
        }
    };
    command.args(args);
    Ok(Some(Launch { command, label }))
}

#[cfg(target_os = "macos")]
fn apple(
    terminal: TerminalName,
    env: impl Fn(&str) -> Option<String>,
    args: &[OsString],
) -> Result<Launch, String> {
    let (script, label, key) = match terminal {
        TerminalName::Ghostty => (
            include_str!("ghostty.applescript"),
            "Ghostty",
            "GHOSTTY_SURFACE_ID",
        ),
        TerminalName::Iterm2 => (
            include_str!("iterm.applescript"),
            "iTerm2",
            "ITERM_SESSION_ID",
        ),
        TerminalName::AppleTerminal => (
            include_str!("terminal.applescript"),
            "Terminal",
            "TERM_SESSION_ID",
        ),
        _ => unreachable!(),
    };
    let argv = args
        .iter()
        .map(|arg| {
            arg.to_str()
                .filter(|s| !s.contains(char::is_control))
                .ok_or("The terminal requires printable UTF-8 paths")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let line = shlex::try_join(argv).map_err(|err| err.to_string())?;
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", script, &line, &env(key).unwrap_or_default()]);
    Ok(Launch { command, label })
}
