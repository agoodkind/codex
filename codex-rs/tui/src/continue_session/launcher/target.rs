use codex_terminal_detection::Multiplexer;
use codex_terminal_detection::TerminalName;
use std::ffi::OsString;

#[derive(Debug)]
pub(super) enum Target {
    Tmux(u64),
    Zellij(String),
    Rex(String),
    WezTerm(String),
    Kitty(u64),
    WindowsTerminal,
    #[cfg(target_os = "macos")]
    Apple(TerminalName),
}

pub(super) fn select(
    name: TerminalName,
    multiplexer: Option<Multiplexer>,
    env: impl Fn(&str) -> Option<String>,
    args: &[OsString],
) -> Result<Option<Target>, String> {
    let required = |key| {
        env(key)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("Missing {key}"))
    };
    let target = match multiplexer {
        Some(Multiplexer::Tmux { .. }) => {
            // TMUX ends with the server PID and numeric session ID.
            let session = required("TMUX")?
                .rsplit_once(',')
                .and_then(|(_, id)| id.parse::<u64>().ok())
                .ok_or("Cannot identify the tmux session")?;
            Target::Tmux(session)
        }
        Some(Multiplexer::Zellij { .. }) => Target::Zellij(required("ZELLIJ_SESSION_NAME")?),
        None if env("SSH_CONNECTION").is_some() || env("SSH_TTY").is_some() => return Ok(None),
        None => match name {
            TerminalName::Rex => Target::Rex(required("REX_BLOCK")?),
            TerminalName::WezTerm => Target::WezTerm(required("WEZTERM_PANE")?),
            TerminalName::Kitty => Target::Kitty(
                required("KITTY_WINDOW_ID")?
                    .parse()
                    .map_err(|_| "Invalid kitty window ID")?,
            ),
            TerminalName::WindowsTerminal
                if cfg!(windows) && !args.iter().any(|arg| arg.to_string_lossy().contains(';')) =>
            {
                Target::WindowsTerminal
            }
            #[cfg(target_os = "macos")]
            TerminalName::Ghostty | TerminalName::AppleTerminal | TerminalName::Iterm2 => {
                Target::Apple(name)
            }
            _ => return Ok(None),
        },
    };
    Ok(Some(target))
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
