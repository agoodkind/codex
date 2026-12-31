//! [ag] Read update times and persist the release check report.
use crate::Daemon;
use crate::fork_release::RequestFailure;
use anyhow::Context;
use anyhow::Result;
use codex_daemon_updates::check::Check;
pub(super) use codex_daemon_updates::check::Operation;
pub(super) use codex_daemon_updates::check::Report;
use std::path::Path;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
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
        let request = error
            .and_then(|err| err.downcast_ref::<RequestFailure>())
            .map(|failure| codex_daemon_updates::check::RequestFailure {
                kind: failure.kind,
                status: failure.status,
                transient: failure.transient,
                retry_after: failure.retry_after,
            });
        Check {
            version: self.version,
            elapsed: self.started.elapsed(),
            pending: self
                .pending
                .map(|deadline| deadline.saturating_duration_since(tokio::time::Instant::now())),
            updated,
            request,
        }
        .finish(previous, error, interval, now, jitter)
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
        self.last.as_ref()?.remaining(now)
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
