//! [ag] Exercise scheduled release discovery with a controlled clock.
use super::*;

use crate::fork_release::VerificationFailure;
use codex_daemon_updates::check::retry_delay;
use pretty_assertions::assert_eq;
use tokio::time::advance;

const INTERVAL: Duration = Duration::from_secs(300);
const VERSION: &str = "0.177.4+ag.19";

fn failed_request(operation: Operation, error: ureq::Error) -> anyhow::Error {
    anyhow::Error::new(RequestFailure::from(error)).context(operation)
}

fn daemon(dir: &Path) -> Daemon {
    Daemon {
        caller: crate::Caller::LifecycleCommand,
        socket_path: dir.join("daemon.sock"),
        pid_file: dir.join("daemon.pid"),
        update_pid_file: dir.join("daemon-updater.pid"),
        operation_lock_file: dir.join("daemon.lock"),
        settings_file: dir.join("settings.json"),
        managed_codex_bin: dir.join("codex"),
    }
}

#[tokio::test]
async fn ag_fork_schedule_respects_custom_intervals_and_disabled_updates() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let daemon = daemon(dir.path());
    let default = if crate::FORK_UPDATES {
        INTERVAL
    } else {
        Duration::from_secs(3600)
    };
    assert_eq!(
        super::super::next_update_delay(&daemon).await,
        Some(default)
    );
    for (enabled, minutes) in [(true, 60), (true, 2), (false, 5)] {
        let settings = serde_json::json!({"updater":{"autoUpdateEnabled":enabled,"updateIntervalMinutes":minutes}});
        std::fs::write(&daemon.settings_file, serde_json::to_vec(&settings)?)?;
        assert_eq!(
            super::super::next_update_delay(&daemon).await,
            enabled.then_some(Duration::from_secs(minutes * 60))
        );
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_manifest_timeout_backs_off_and_recovers_once() {
    let error = failed_request(
        Operation::Manifest,
        ureq::Error::Timeout(ureq::Timeout::Global),
    );
    let mut last = None;
    for (index, seconds) in [60, 60, 60, 120, 300, 300].into_iter().enumerate() {
        let attempt = Attempt::start(VERSION);
        advance(Duration::from_secs(15)).await;
        let (report, delay) =
            attempt.finish(last.as_ref(), Some(&error), false, INTERVAL, 1000, 0.0);
        assert_eq!(report.failure.as_deref(), Some("timeout"));
        assert_eq!(report.elapsed_ms, 15000);
        assert_eq!(report.timeout_ms, Some(15000));
        assert_eq!(delay, Duration::from_secs(seconds));
        assert_eq!(report.next_check_at_ms, Some(1000 + seconds * 1000));
        let longest =
            retry_delay(index as u32 + 1, INTERVAL, 1.0).max(crate::fork_release::INTERVAL);
        assert!(longest >= delay && longest <= delay.mul_f64(1.1) && longest <= INTERVAL);
        last = Some(report);
    }
    let (recovered, delay) =
        Attempt::start(VERSION).finish(last.as_ref(), None, false, INTERVAL, 2000, 0.0);
    assert_eq!(delay, INTERVAL);
    assert_eq!(
        recovered.event(last.as_ref()),
        Some("release_check_recovered")
    );
    assert_eq!(recovered.consecutive_failures, 0);
    assert_eq!(recovered.last_success_at_ms, Some(2000));
    assert_eq!(recovered.event(Some(&recovered)), None);
    let (failed, delay) =
        Attempt::start(VERSION).finish(Some(&recovered), Some(&error), false, INTERVAL, 3000, 0.0);
    assert_eq!(failed.last_success_at_ms, Some(2000));
    assert_eq!(delay, Duration::from_secs(60));
}

#[test]
fn ag_only_transient_manifest_failures_schedule_early_checks() -> Result<()> {
    for (operation, error, expected) in [
        (Operation::Manifest, ureq::Error::HostNotFound, 60),
        (
            Operation::Manifest,
            ureq::Error::Timeout(ureq::Timeout::Connect),
            60,
        ),
        (Operation::Manifest, ureq::Error::StatusCode(408), 60),
        (Operation::Manifest, ureq::Error::StatusCode(429), 60),
        (Operation::Manifest, ureq::Error::StatusCode(503), 60),
        (Operation::Manifest, ureq::Error::StatusCode(404), 300),
        (
            Operation::Manifest,
            ureq::Error::Tls("sensitive detail"),
            300,
        ),
        (Operation::Archive, ureq::Error::StatusCode(503), 300),
    ] {
        let error = failed_request(operation, error);
        let (report, delay) =
            Attempt::start(VERSION).finish(None, Some(&error), false, INTERVAL, 1000, 0.0);
        assert_eq!(delay, Duration::from_secs(expected));
        assert_eq!(report.operation, operation);
        assert!(!serde_json::to_string(&report)?.contains("sensitive"));
    }
    for (error, kind) in [
        (
            anyhow::anyhow!("sensitive").context(Operation::ValidateManifest),
            "invalidManifest",
        ),
        (
            anyhow::Error::new(VerificationFailure::Checksum).context(Operation::Verify),
            "checksum",
        ),
        (
            anyhow::Error::new(VerificationFailure::Signature).context(Operation::Verify),
            "signature",
        ),
        (anyhow::anyhow!("sensitive install detail"), "installation"),
    ] {
        let (report, delay) =
            Attempt::start(VERSION).finish(None, Some(&error), false, INTERVAL, 1000, 0.0);
        assert_eq!(delay, INTERVAL);
        assert_eq!(report.failure.as_deref(), Some(kind));
        assert!(!serde_json::to_string(&report)?.contains("sensitive"));
    }
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_release_rate_limit_survives_restart() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let daemon = daemon(dir.path());
    let error = anyhow::Error::new(RequestFailure {
        kind: "http",
        status: Some(429),
        retry_after: Some(Duration::from_secs(900)),
        transient: true,
    })
    .context(Operation::Manifest);
    let mut schedule = Schedule::default();
    assert_eq!(schedule.initial_delay(), None);
    let delay = schedule
        .record(
            &daemon,
            Attempt::start(VERSION),
            Some(&error),
            false,
            INTERVAL,
        )
        .await;
    assert_eq!(delay, Duration::from_secs(900));
    let status = diagnostics(&daemon, true)
        .await?
        .context("Missing release status")?;
    assert_eq!(status["httpStatus"], 429);
    assert_eq!(status["nextCheckAtMs"], status["retryAfterUntilMs"]);
    let restored = Schedule::load(&daemon).await;
    assert!(
        restored
            .initial_delay()
            .is_some_and(|delay| delay > INTERVAL)
    );
    assert!(
        diagnostics(&daemon, false)
            .await?
            .context("Missing release status")?["nextCheckAtMs"]
            .is_null()
    );
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_release_retry_survives_restart_and_manual_failure() -> Result<()> {
    let archive = failed_request(Operation::Archive, ureq::Error::StatusCode(503));
    let timeout = failed_request(
        Operation::Manifest,
        ureq::Error::Timeout(ureq::Timeout::Global),
    );
    let (previous, _) =
        Attempt::start(VERSION).finish(None, Some(&archive), false, INTERVAL, 0, 0.0);
    let (report, delay) =
        Attempt::start(VERSION).finish(Some(&previous), Some(&timeout), false, INTERVAL, 1000, 0.0);
    assert_eq!(report.consecutive_failures, 2);
    assert_eq!(delay, Duration::from_secs(60));
    let schedule = Schedule { last: Some(report) };
    assert_eq!(schedule.remaining(6000), Some(Duration::from_secs(55)));
    let mut manual = Attempt::start(VERSION);
    manual.keep_deadline(tokio::time::Instant::now() + Duration::from_secs(10));
    advance(Duration::from_secs(3)).await;
    let (_, delay) = manual.finish(
        schedule.last.as_ref(),
        Some(&timeout),
        false,
        INTERVAL,
        9000,
        0.0,
    );
    assert_eq!(delay, Duration::from_secs(7));
    let home = tempfile::tempdir()?;
    let daemon = daemon(home.path());
    std::fs::write(
        daemon.update_pid_file.with_extension("check.json"),
        b"invalid",
    )?;
    let status = diagnostics(&daemon, true)
        .await?
        .context("Missing status error")?;
    assert_eq!(status["failure"], "unreadableStatus");
    Ok(())
}

#[tokio::test(start_paused = true)]
async fn ag_thousand_failed_checks_bound_state_and_log_volume() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let daemon = daemon(dir.path());
    let error = failed_request(
        Operation::Manifest,
        ureq::Error::Timeout(ureq::Timeout::Global),
    );
    let mut schedule = Schedule::default();
    let metrics = tokio::runtime::Handle::current().metrics();
    let tasks = metrics.num_alive_tasks();
    let mut records = 0;
    for index in 1..=1000 {
        let (report, delay) = Attempt::start(VERSION).finish(
            schedule.last.as_ref(),
            Some(&error),
            false,
            INTERVAL,
            1000,
            0.0,
        );
        if report.event(schedule.last.as_ref()).is_some() {
            records += 1;
        }
        schedule
            .record(
                &daemon,
                Attempt::start(VERSION),
                Some(&error),
                false,
                INTERVAL,
            )
            .await;
        advance(delay).await;
        assert_eq!(
            schedule
                .last
                .as_ref()
                .context("Missing report")?
                .consecutive_failures,
            index
        );
        assert!(metrics.num_alive_tasks() <= tasks);
    }
    assert_eq!(records, 10);
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    assert!(std::fs::metadata(daemon.update_pid_file.with_extension("check.json"))?.len() < 1024);
    let status = diagnostics(&daemon, true)
        .await?
        .context("Missing release status")?;
    assert_eq!(status["consecutiveFailures"], 1000);
    assert_eq!(status["failure"], "timeout");
    Ok(())
}
