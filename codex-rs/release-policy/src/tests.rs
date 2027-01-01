use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_release_notice_becomes_stale_only_after_six_hours() -> Result<()> {
    let checked = "2026-12-11T12:00:00Z".parse::<DateTime<Utc>>()?;
    let report = serde_json::json!({
        "upstream": "0.178.0",
        "state": "integrating",
        "updated_at": checked,
        "detail": "Testing",
        "url": "https://github.com/agoodkind/codex/pull/12"
    });
    let health = Health::from_status(
        &serde_json::to_vec(&report)?,
        &Version::new(0, 178, 0),
        checked,
    )?;
    let deadline = checked + Duration::hours(6);
    let notice = |now| health.notice(now, "v0.177.3+ag.1", Mode::Inspect);
    assert_eq!(notice(deadline), ForkNotice::Testing("0.178.0".into()));
    assert_eq!(notice(deadline + Duration::seconds(1)), ForkNotice::Stale);
    Ok(())
}

#[test]
fn ag_installation_preserves_a_newer_selected_cli() {
    use crate::Installation;
    use crate::Mode;

    let running = (semver::Version::new(1, 0, 0), 1);
    let target = (semver::Version::new(1, 0, 0), 2);
    let selected = (semver::Version::new(1, 0, 0), 3);
    assert!(!crate::qualifies_for_installation(
        Mode::Inspect,
        &target,
        &running
    ));
    assert!(crate::qualifies_for_installation(
        Mode::Startup,
        &target,
        &running
    ));
    assert_eq!(
        crate::installation(&target, Some(&selected), || panic!(
            "unexpected executable check"
        )),
        Installation::SelectedIsNewer
    );
    assert_eq!(
        crate::installation(&target, Some(&target), || true),
        Installation::AlreadyInstalled
    );
    assert_eq!(
        crate::installation(&target, Some(&target), || false),
        Installation::Install
    );
}
