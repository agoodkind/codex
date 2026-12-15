use super::*;

#[test]
fn running_daemon_replacement_prompt() {
    let request = InstallRequest {
        source: "/cli/package".into(),
        version: "0.0.0".into(),
        destination: "/home/packages/app-server-daemon".into(),
        installed_version: Some("0.152.0".into()),
        action: DaemonInstallAction::Restart,
        // [ag] Exercise the prompt for a pinned daemon.
        automatic_updates: false,
    };
    insta::assert_snapshot!(describe_install(&request), @r"
    Replace installed daemon version 0.152.0 with CLI version 0.0.0 from /cli/package.
    The daemon package will be installed in /home/packages/app-server-daemon.
    The selected package will be pinned. Run `codex app-server daemon update` to return to production updates.
    The running daemon will restart. This may interrupt active or queued work.
    ");
}

#[test]
fn ag_cli_update_distinguishes_handoff_from_package_verification() {
    let mut request = InstallRequest {
        source: "/cli/package".into(),
        version: "0.177.4+ag.14".into(),
        destination: "/home/packages/app-server-daemon".into(),
        installed_version: Some("0.177.4+ag.13".into()),
        action: DaemonInstallAction::Handoff,
        automatic_updates: true,
    };
    let live = describe_install(&request);
    assert!(live.contains("transfer active chats and queued messages"));
    assert!(!live.contains("restart"));
    request.installed_version = Some(request.version.clone());
    request.action = DaemonInstallAction::VerifyCurrent;
    let current = describe_install(&request);
    assert!(current.contains("Verify that the running daemon uses CLI version 0.177.4+ag.14"));
    assert!(current.contains("will not restart"));
    assert!(!current.contains("Replace installed"));
    request.action = DaemonInstallAction::Stopped;
    let stopped = describe_install(&request);
    assert!(!stopped.contains("restart"));
    assert!(!stopped.contains("transfer active chats"));
}
