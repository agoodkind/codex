//! Confirmation for copying the invoking CLI package into a daemon installation.

use std::io::IsTerminal;

use anyhow::Result;
use codex_app_server_daemon::DaemonInstallAction;
use codex_app_server_daemon::InstallRequest;

pub(crate) fn confirm_install(request: &InstallRequest, yes: bool) -> Result<bool> {
    eprintln!("{}", describe_install(request));
    if yes {
        return Ok(true);
    }
    anyhow::ensure!(
        std::io::stdin().is_terminal() && std::io::stderr().is_terminal(),
        "daemon installation requires confirmation; rerun with --yes to copy this CLI package"
    );
    let prompt = match request.action {
        DaemonInstallAction::VerifyCurrent => "Verify this package? [y/N]: ",
        _ => "Copy this package? [y/N]: ",
    };
    let confirmed = crate::confirm(prompt)?;
    if !confirmed {
        eprintln!("Daemon installation cancelled.");
    }
    Ok(confirmed)
}

fn describe_install(request: &InstallRequest) -> String {
    // [ag] Verification compares the complete package before reporting an unchanged daemon.
    if request.action == DaemonInstallAction::VerifyCurrent {
        return format!(
            "Verify that the running daemon uses CLI version {} from {}. Codex will not restart the daemon.",
            request.version,
            request.source.display(),
        );
    }
    // [ag] Explain whether the copied daemon will check for fork releases.
    let mut message = format!(
        "Replace installed daemon version {} with CLI version {} from {}.\nThe daemon package will be installed in {}.",
        request.installed_version.as_deref().unwrap_or("unknown"),
        request.version,
        request.source.display(),
        request.destination.display()
    );
    if request.automatic_updates {
        message.push_str(
            "\nThe daemon will check for fork releases when automatic updates are enabled.",
        );
    } else {
        message.push_str("\nThe selected package will be pinned. Run `codex app-server daemon update` to return to production updates.");
    }
    match request.action {
        DaemonInstallAction::Handoff => message
            .push_str("\nCodex will transfer active chats and queued messages to the new daemon."),
        DaemonInstallAction::Restart => message.push_str(
            "\nThe running daemon will restart. This may interrupt active or queued work.",
        ),
        DaemonInstallAction::Stopped | DaemonInstallAction::VerifyCurrent => {}
    }
    message
}

#[cfg(test)]
#[path = "daemon_install_tests.rs"]
mod tests;
