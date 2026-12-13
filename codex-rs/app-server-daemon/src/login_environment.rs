//! [ag] Initialize managed sessions from the account's login shell.

use nix::unistd::User;
use nix::unistd::geteuid;
use std::collections::HashMap;
use std::io;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const MARKER: &[u8] = b"\0codex-login-environment\0";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn login_environment() -> io::Result<HashMap<String, String>> {
    let user = User::from_uid(geteuid())?
        .ok_or_else(|| io::Error::other("Cannot find the Codex daemon's user account"))?;
    let mut shell = Command::new(&user.shell);
    // An updater can still have the environment from a previous login.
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
        .map_err(|err| io::Error::other(format!("Cannot start the Codex login shell: {err}")))?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "Codex login shell failed with {}. Check the shell startup files.",
            output.status
        )));
    }
    parse_exports(&output.stdout)
}

fn parse_exports(stdout: &[u8]) -> io::Result<HashMap<String, String>> {
    let invalid = || io::Error::other("The login shell did not return a complete environment");
    let offset = stdout
        .windows(MARKER.len())
        .position(|window| window == MARKER)
        .ok_or_else(invalid)?;
    let records = stdout[offset + MARKER.len()..]
        .strip_suffix(b"\0")
        .ok_or_else(invalid)?;
    let mut vars = HashMap::new();
    for record in records.split(|byte| *byte == 0) {
        let entry = std::str::from_utf8(record).map_err(|_| invalid())?;
        let (key, value) = entry.split_once('=').ok_or_else(invalid)?;
        if key.is_empty() {
            return Err(invalid());
        }
        vars.insert(key.to_string(), value.to_string());
    }
    Ok(vars)
}

#[cfg(test)]
mod tests {
    use super::parse_exports;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_login_environment_ignores_banners_and_preserves_exports() {
        let vars = parse_exports(
            b"welcome\n\0codex-login-environment\0PATH=/bin:/opt/bin\0EMPTY=\0VALUE=a=b\nc\0",
        )
        .unwrap();
        assert_eq!(vars.len(), 3);
        assert_eq!(vars["PATH"], "/bin:/opt/bin");
        assert_eq!(vars["EMPTY"], "");
        assert_eq!(vars["VALUE"], "a=b\nc");
    }

    #[test]
    fn ag_login_environment_rejects_partial_output_without_logging_values() {
        for output in [
            b"KEY=sensitive\0".as_slice(),
            b"\0codex-login-environment\0KEY=sensitive",
            b"\0codex-login-environment\0sensitive\0",
        ] {
            let error = parse_exports(output).unwrap_err();
            assert!(!error.to_string().contains("sensitive"));
        }
    }
}
