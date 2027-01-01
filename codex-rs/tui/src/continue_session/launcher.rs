mod target; // [ag] Select a launch target before building a process command.
use codex_terminal_detection::TerminalInfo;
#[cfg(target_os = "macos")]
use codex_terminal_detection::TerminalName;
use std::ffi::OsString;
use std::path::Path;
use target::Target;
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

    let Some(target) = target::select(terminal.name, terminal.multiplexer, &env, &args)? else {
        return Ok(None);
    };
    let (mut command, label) = match target {
        Target::Tmux(session) => {
            let mut cmd = Command::new("tmux");
            cmd.args(["new-window", "-t", &format!("${session}:"), "-c"])
                .arg(cwd);
            (cmd, "tmux")
        }
        Target::Zellij(session) => {
            let mut cmd = Command::new("zellij");
            cmd.args(["--session", &session, "action", "new-tab", "--cwd"])
                .arg(cwd)
                .arg("--");
            (cmd, "Zellij")
        }
        Target::Rex(block) => {
            let mut cmd = Command::new("rex");
            cmd.args(["run", "-s", &block, "--shell=none", "-c"])
                .arg(cwd)
                .arg("--");
            (cmd, "Rex")
        }
        Target::WezTerm(pane) => {
            let mut cmd = Command::new("wezterm");
            cmd.args(["cli", "spawn", "--pane-id", &pane, "--cwd"])
                .arg(cwd)
                .arg("--");
            (cmd, "WezTerm")
        }
        Target::Kitty(id) => {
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
        Target::WindowsTerminal => {
            // wt -w 0 targets the last active window, which can change while a reply runs.
            let mut cmd = Command::new("wt.exe");
            cmd.args(["-w", "new", "new-tab", "-d"]).arg(cwd);
            (cmd, "Windows Terminal")
        }
        #[cfg(target_os = "macos")]
        Target::Apple(name) => return apple(name, env, &args).map(Some),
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
