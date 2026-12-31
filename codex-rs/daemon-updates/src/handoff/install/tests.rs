use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_automatic_checks_keep_official_releases_on_their_channel() -> Result<()> {
    assert_eq!(
        select("0.180.0-linux", true, false, "linux")?,
        Installer::Upstream
    );
    assert_eq!(select("0.180.0-mac", true, true, "mac")?, Installer::Stop);
    assert_eq!(
        select("0.180.0-mac", false, true, "mac")?,
        Installer::Fork("0.180.0")
    );
    assert_eq!(
        select("0.180.0+ag.2-linux", true, false, "linux")?,
        Installer::Fork("0.180.0+ag.2")
    );
    assert_eq!(
        select("0.180.0+ag.2-mac", true, false, "linux")?,
        Installer::Upstream
    );
    assert!(select("0.180.0-linux", false, true, "mac").is_err());
    Ok(())
}

#[test]
fn ag_a_local_or_prerelease_package_cannot_enable_automatic_updates() {
    for version in ["0.0.0", "invalid", "0.180.0-alpha.1"] {
        let package = Package::classify(version, FORK_TARGET, true);
        assert!(!package.stable);
        assert!(!package.automatic);
    }
    assert!(Package::classify("0.180.0", FORK_TARGET, true).automatic);
    assert_eq!(
        Package::classify("0.180.0", FORK_TARGET, false).automatic,
        APPLE_SILICON
    );
    assert_eq!(
        Package::classify("0.180.0+ag.2", FORK_TARGET, false).automatic,
        FORK_UPDATES
    );
}

#[test]
fn ag_package_verification_requires_the_selected_release() -> Result<()> {
    let current = format!("0.180.0+ag.2-{FORK_TARGET}");
    let target = format!("0.180.0+ag.3-{FORK_TARGET}");
    let installation = Installation {
        running: true,
        replacing: true,
        automatic: true,
        same_root: true,
        previous: Some(Path::new(&current)),
    };
    if FORK_UPDATES {
        assert_eq!(
            installation.action(&current, || Ok(true))?,
            DaemonInstallAction::VerifyCurrent
        );
        assert_eq!(
            installation.action(&target, || Ok(true))?,
            DaemonInstallAction::Handoff
        );
    }
    assert_eq!(
        installation.action(&target, || Ok(false))?,
        DaemonInstallAction::Restart
    );
    let stopped = Installation {
        running: false,
        ..installation
    };
    assert_eq!(
        stopped.action(&target, || panic!("stopped daemon"))?,
        DaemonInstallAction::Stopped
    );
    Ok(())
}
