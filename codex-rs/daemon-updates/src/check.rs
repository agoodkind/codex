//! [ag] Decide the next release check and record its result without network or filesystem access.

use crate::ARCHIVE_TIMEOUT;
use crate::CONNECT_TIMEOUT;
use crate::METADATA_TIMEOUT;
use crate::VerificationFailure;
use serde::Deserialize;
use serde::Serialize;
use std::time::Duration;

pub mod metadata;

pub const INTERVAL: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Operation {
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
pub struct Report {
    daemon_version: String,
    status: Status,
    pub operation: Operation,
    checked_at_ms: u64,
    pub elapsed_ms: u64,
    pub last_success_at_ms: Option<u64>,
    pub next_check_at_ms: Option<u64>,
    pub failure: Option<String>,
    http_status: Option<u16>,
    pub timeout_ms: Option<u64>,
    pub consecutive_failures: u32,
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

fn after(now: u64, delay: Duration) -> u64 {
    now.saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX))
}

pub fn retry_delay(failures: u32, interval: Duration, jitter: f64) -> Duration {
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

pub struct RequestFailure {
    pub kind: &'static str,
    pub status: Option<u16>,
    pub retry_after: Option<Duration>,
    pub transient: bool,
}

pub struct Check {
    pub version: String,
    pub elapsed: Duration,
    pub pending: Option<Duration>,
    pub updated: bool,
    pub request: Option<RequestFailure>,
}

impl Check {
    pub fn finish(
        self,
        previous: Option<&Report>,
        error: Option<&anyhow::Error>,
        interval: Duration,
        now: u64,
        jitter: f64,
    ) -> (Report, Duration) {
        let mut report = Report {
            daemon_version: self.version,
            status: if self.updated {
                Status::Updated
            } else {
                Status::Current
            },
            operation: if self.updated {
                Operation::Install
            } else {
                Operation::Manifest
            },
            checked_at_ms: now,
            elapsed_ms: self.elapsed.as_millis() as u64,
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
            let request = self.request.as_ref();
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
                        .max(INTERVAL);
                }
                if let Some(after_delay) = request.retry_after {
                    report.retry_after_until_ms = report
                        .retry_after_until_ms
                        .max(Some(after(now, after_delay)));
                }
            }
        }
        if let Some(pending) = self.pending {
            delay = delay.min(pending);
        }
        if let Some(until) = report.retry_after_until_ms {
            delay = delay.max(Duration::from_millis(until.saturating_sub(now)));
        }
        report.next_check_at_ms = Some(after(now, delay));
        (report, delay)
    }
}

impl Report {
    pub fn remaining(&self, now: u64) -> Option<Duration> {
        let deadline = self.next_check_at_ms.max(self.retry_after_until_ms)?;
        Some(Duration::from_millis(deadline.saturating_sub(now)))
    }

    pub fn event(&self, previous: Option<&Self>) -> Option<&'static str> {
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
