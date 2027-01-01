//! Confirmation for copying the invoking CLI package into a daemon installation.

use std::io::IsTerminal;

use anyhow::Result;
use codex_app_server_daemon::InstallRequest;

mod confirmation; // [ag]

pub(crate) fn confirm_install(request: &InstallRequest, yes: bool) -> Result<bool> {
    eprintln!("{}", confirmation::describe_install(request));
    if yes {
        return Ok(true);
    }
    anyhow::ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "daemon installation requires confirmation; rerun with --yes to copy this CLI package"
    );
    let prompt = confirmation::prompt(request);
    let confirmed = crate::confirm(prompt)?;
    if !confirmed {
        eprintln!("Daemon installation cancelled.");
    }
    Ok(confirmed)
}
