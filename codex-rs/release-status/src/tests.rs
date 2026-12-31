use super::*;
use anyhow::Result;
use chrono::Duration;
use pretty_assertions::assert_eq;
use semver::Version;

fn now() -> DateTime<Utc> {
    "2026-12-11T12:00:00Z".parse().unwrap()
}

#[test]
fn ag_published_forks_override_older_build_reports() -> Result<()> {
    let version = |revision| format!("0.178.0+ag.{revision}");
    let running = version(5);
    let metadata = serde_json::json!({
        "upstream": "0.178.0",
        "state": "integrating",
        "updated_at": now(),
        "detail": "Signing failed.",
        "url": "https://github.com/agoodkind/codex/actions/runs/10"
    });
    let mut health = Health::from_status(
        &serde_json::to_vec(&metadata)?,
        &Version::new(0, 178, 0),
        now(),
    )?;
    let ready = || ForkNotice::Ready(format!("v{}", version(6)));
    for (published, building, expected, manual) in [
        (5, 5, ForkNotice::Current, "is current"),
        (5, 4, ForkNotice::Current, "is current"),
        (
            5,
            6,
            ForkNotice::BuildingRevision(Some(version(6))),
            "building 0.178.0+ag.6",
        ),
        (6, 6, ready(), "ready for the next launch"),
        (6, 7, ready(), "ready for the next launch"),
        (
            4,
            5,
            ForkNotice::Outdated,
            "Release information is out of date",
        ),
    ] {
        health.latest = Some(format!("v{}", version(published)));
        health.status.detail = format!("Building {}", version(building));
        let status = health.banner(now(), &running, Mode::Startup);
        assert_eq!(status.notice, expected);
        let output = health.display(now(), &running, Mode::Install);
        assert!(output.contains(manual), "{output}");
        if published == 6 {
            assert_eq!(
                health.banner(now(), &running, Mode::Inspect).notice,
                ForkNotice::Available(format!("v{}", version(6)))
            );
        }
    }

    health.latest = Some(format!("v{}", version(9)));
    health.status.detail = format!("Building {}", version(10));
    assert_eq!(
        health.banner(now(), &version(9), Mode::Inspect).notice,
        ForkNotice::BuildingRevision(Some(version(10)))
    );
    health.latest = Some(format!("v{}", version(10)));
    health.status.detail = format!("Building {}", version(9));
    let complete = health.banner(now() + Duration::hours(7), &version(10), Mode::Inspect);
    assert_eq!(complete.notice, ForkNotice::Current);
    assert_eq!(complete.workflow, None);
    Ok(())
}
