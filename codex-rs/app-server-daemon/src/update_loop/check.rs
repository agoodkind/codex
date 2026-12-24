//! [ag] Track scheduled checks separately from installation and handoff recovery.
use crate::Daemon;
use crate::fork_release::ARCHIVE_TIMEOUT;
use crate::fork_release::CONNECT_TIMEOUT;
use crate::fork_release::METADATA_TIMEOUT;
use crate::fork_release::RequestFailure;
use crate::fork_release::VerificationFailure;
use anyhow::Context;
use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;
use std::path::Path;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Operation {
    Manifest,
    ValidateManifest,
    Archive,
    Verify,
    Install,
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Manifest => "Cannot fetch the release manifest",
            Self::ValidateManifest => "Invalid release manifest",
            Self::Archive => "Cannot download the release archive",
            Self::Verify => "Cannot verify the release package",
            Self::Install => "Cannot install the daemon update",
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Report {
    daemon_version: String,
    status: Status,
    operation: Operation,
    checked_at_ms: u64,
    elapsed_ms: u64,
    last_success_at_ms: Option<u64>,
    next_check_at_ms: Option<u64>,
    failure: Option<String>,
    http_status: Option<u16>,
    timeout_ms: Option<u64>,
    consecutive_failures: u32,
    #[serde(default)]
    transient_manifest_failures: u32,
    retry_after_until_ms: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Current,
    Updated,
    Failed,
}

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn after(now: u64, delay: Duration) -> u64 {
    now.saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX))
}

fn retry_delay(failures: u32, interval: Duration, jitter: f64) -> Duration {
    let base = match failures {
        1 => 15,
        2 => 30,
        3 => 60,
        4 => 120,
        _ => 300,
    };
    Duration::from_secs(base)
        .mul_f64(1.0 + 0.1 * jitter)
        .min(interval)
        .min(Duration::from_secs(300))
}

pub(super) struct Attempt {
    version: String,
    started: tokio::time::Instant,
    pending: Option<tokio::time::Instant>,
}

impl Attempt {
    pub(super) fn start(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            started: tokio::time::Instant::now(),
            pending: None,
        }
    }

    pub(super) fn keep_deadline(&mut self, deadline: tokio::time::Instant) {
        self.pending = Some(deadline);
    }

    fn finish(
        self,
        previous: Option<&Report>,
        error: Option<&anyhow::Error>,
        updated: bool,
        interval: Duration,
        now: u64,
        jitter: f64,
    ) -> (Report, Duration) {
        let mut report = Report {
            daemon_version: self.version,
            status: if updated {
                Status::Updated
            } else {
                Status::Current
            },
            operation: if updated {
                Operation::Install
            } else {
                Operation::Manifest
            },
            checked_at_ms: now,
            elapsed_ms: self.started.elapsed().as_millis() as u64,
            last_success_at_ms: Some(now),
            next_check_at_ms: None,
            failure: None,
            http_status: None,
            timeout_ms: None,
            consecutive_failures: 0,
            transient_manifest_failures: 0,
            retry_after_until_ms: previous
                .and_then(|p| p.retry_after_until_ms)
                .filter(|until| *until > now),
        };
        let mut delay = interval;
        if let Some(error) = error {
            report.status = Status::Failed;
            report.last_success_at_ms = previous.and_then(|p| p.last_success_at_ms);
            let operation = error
                .downcast_ref::<Operation>()
                .copied()
                .unwrap_or(Operation::Install);
            report.operation = operation;
            let request = error.downcast_ref::<RequestFailure>();
            let kind = match (
                operation,
                request,
                error.downcast_ref::<VerificationFailure>(),
            ) {
                (_, Some(failure), _) => failure.kind,
                (_, _, Some(VerificationFailure::Signature)) => "signature",
                (_, _, Some(VerificationFailure::Checksum)) => "checksum",
                (Operation::ValidateManifest, _, _) => "invalidManifest",
                (Operation::Verify, _, _) => "invalidPackage",
                (Operation::Install, _, _) => "installation",
                _ => "request",
            };
            report.failure = Some(kind.to_owned());
            report.consecutive_failures =
                previous.map_or(1, |p| p.consecutive_failures.saturating_add(1));
            if let Some(request) = request {
                report.http_status = request.status;
                let timeout = match (operation, request.kind) {
                    (_, "connectTimeout") => CONNECT_TIMEOUT,
                    (Operation::Archive, _) => ARCHIVE_TIMEOUT,
                    _ => METADATA_TIMEOUT,
                };
                report.timeout_ms = Some(timeout.as_millis() as u64);
                if operation == Operation::Manifest && request.transient {
                    report.transient_manifest_failures =
                        previous.map_or(1, |p| p.transient_manifest_failures.saturating_add(1));
                    // [ag] The CLI and daemon share the same manifest reservation.
                    delay = retry_delay(report.transient_manifest_failures, interval, jitter)
                        .max(crate::fork_release::INTERVAL);
                }
                if let Some(after_delay) = request.retry_after {
                    report.retry_after_until_ms = report
                        .retry_after_until_ms
                        .max(Some(after(now, after_delay)));
                }
            }
        }
        if let Some(pending) = self.pending {
            delay = delay.min(pending.saturating_duration_since(tokio::time::Instant::now()));
        }
        if let Some(until) = report.retry_after_until_ms {
            delay = delay.max(Duration::from_millis(until.saturating_sub(now)));
        }
        report.next_check_at_ms = Some(after(now, delay));
        (report, delay)
    }
}

impl Report {
    fn event(&self, previous: Option<&Self>) -> Option<&'static str> {
        if self.failure.is_none() {
            return previous
                .is_some_and(|p| p.failure.is_some())
                .then_some("release_check_recovered");
        }
        let repeated = previous.is_some_and(|p| {
            p.operation == self.operation
                && p.failure == self.failure
                && p.http_status == self.http_status
        });
        (!repeated || self.consecutive_failures.is_power_of_two()).then_some("release_check_failed")
    }
}

#[derive(Default)]
pub(super) struct Schedule {
    last: Option<Report>,
}

impl Schedule {
    pub(super) async fn load(daemon: &Daemon) -> Self {
        match read(daemon).await {
            Ok(last) => Self { last },
            Err(_) => {
                crate::diagnostics::event("release_check_unreadable", ());
                Self::default()
            }
        }
    }

    /// Every terminal can report the same release. Keep the delay after a failed attempt.
    #[cfg(target_os = "macos")]
    pub(super) fn retrying(&self) -> bool {
        self.last
            .as_ref()
            .is_some_and(|report| report.failure.is_some())
    }

    pub(super) fn initial_delay(&self) -> Option<Duration> {
        self.remaining(timestamp())
    }

    fn remaining(&self, now: u64) -> Option<Duration> {
        let report = self.last.as_ref()?;
        let deadline = report.next_check_at_ms.max(report.retry_after_until_ms)?;
        Some(Duration::from_millis(deadline.saturating_sub(now)))
    }

    pub(super) async fn record(
        &mut self,
        daemon: &Daemon,
        attempt: Attempt,
        error: Option<&anyhow::Error>,
        updated: bool,
        interval: Duration,
    ) -> Duration {
        let (report, delay) = attempt.finish(
            self.last.as_ref(),
            error,
            updated,
            interval,
            timestamp(),
            rand::random(),
        );
        if let Some(event) = report.event(self.last.as_ref()) {
            crate::diagnostics::event(event, &report);
        }
        let path = daemon.update_pid_file.with_extension("check.json");
        let payload = serde_json::to_vec(&report);
        self.last = Some(report);
        let saved = tokio::task::spawn_blocking(move || write(&path, &payload?)).await;
        if !matches!(saved, Ok(Ok(()))) {
            crate::diagnostics::event("release_check_write_failed", ());
        }
        delay
    }
}

fn write(path: &Path, payload: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().context("Missing daemon directory")?)?;
    file.write_all(payload)?;
    file.persist(path)?;
    Ok(())
}

async fn read(daemon: &Daemon) -> Result<Option<Report>> {
    let path = daemon.update_pid_file.with_extension("check.json");
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).context("Invalid daemon release check status")?,
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) async fn diagnostics(
    daemon: &Daemon,
    enabled: bool,
) -> Result<Option<serde_json::Value>> {
    let mut report = match read(daemon).await {
        Ok(Some(report)) => report,
        Ok(None) => return Ok(None),
        Err(_) => {
            return Ok(Some(
                serde_json::json!({"status":"unavailable","failure":"unreadableStatus"}),
            ));
        }
    };
    if !enabled {
        report.next_check_at_ms = None;
    }
    Ok(Some(serde_json::to_value(report)?))
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
