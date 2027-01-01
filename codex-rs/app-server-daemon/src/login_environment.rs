//! [ag] Initialize managed sessions from each account's login shell.

use nix::unistd::User;
use nix::unistd::geteuid;
use std::collections::HashMap;
use std::io;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

mod exports; // [ag]
use exports::parse_exports;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn login_environment() -> io::Result<HashMap<String, String>> {
    let user = User::from_uid(geteuid())?
        .ok_or_else(|| io::Error::other("Codex could not identify its user account."))?;
    let mut shell = Command::new(&user.shell);
    // An updater can inherit variables from a previous login.
    shell
        .env_clear()
        .env("HOME", &user.dir)
        .env("SHELL", &user.shell)
        .env("USER", &user.name)
        .env("LOGNAME", &user.name)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .current_dir(&user.dir)
        .args(["-ilc", include_str!("login_environment.sh")])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for key in ["LANG", "LC_ALL", "LC_CTYPE", "TMPDIR", "SSH_AUTH_SOCK"] {
        if let Some(value) = std::env::var_os(key) {
            shell.env(key, value);
        }
    }
    let output = tokio::time::timeout(LOGIN_TIMEOUT, shell.output())
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Codex login shell timed out"))?
        .map_err(|err| io::Error::other(format!("Codex could not start a login shell. {err}")))?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Login shell exited with {}. Check shell startup files.",
            output.status
        )));
    }
    parse_exports(&output.stdout)
}
