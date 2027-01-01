use super::*;
use pretty_assertions::assert_eq;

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
