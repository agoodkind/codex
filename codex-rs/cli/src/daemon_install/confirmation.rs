use codex_app_server_daemon::DaemonInstallAction;
use codex_app_server_daemon::InstallRequest;

pub(super) fn prompt(request: &InstallRequest) -> &'static str {
    match request.action {
        DaemonInstallAction::VerifyCurrent => "Verify this package? [y/N]: ",
        _ => "Copy this package? [y/N]: ",
    }
}

pub(super) fn describe_install(request: &InstallRequest) -> String {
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
mod tests;
