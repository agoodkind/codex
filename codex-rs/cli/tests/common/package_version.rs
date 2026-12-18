// [ag] Package fixtures must match the executable, including its fork revision.
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::process::Command;

pub fn cli_version(mut command: Command) -> Result<String> {
    let output = command.arg("--version").output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let banner = std::str::from_utf8(&output.stdout)?.trim();
    let version = banner
        .strip_prefix("codex-cli ")
        .context("Expected codex-cli version")?;
    ensure!(!version.is_empty(), "Missing CLI version");
    Ok(version.to_owned())
}
