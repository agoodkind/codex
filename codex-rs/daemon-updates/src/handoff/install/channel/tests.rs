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
