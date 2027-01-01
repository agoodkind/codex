//! [ag] Decide when a release check may reuse a previous response or retry a failed request.

use super::INTERVAL;
use std::io::ErrorKind;
use std::time::Duration;
use std::time::SystemTime;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub enum Cache {
    RetryAfter(Duration),
    Refresh,
    Reuse,
}

/// Manual checks bypass the shared cache but still respect the server's retry deadline.
pub fn cached(
    attempted: Option<SystemTime>,
    retry_at: Option<SystemTime>,
    now: SystemTime,
    manual: bool,
) -> Cache {
    if let Some(delay) = retry_at.and_then(|time| time.duration_since(now).ok())
        && !delay.is_zero()
    {
        return Cache::RetryAfter(delay);
    }
    if !manual
        && attempted
            .and_then(|time| now.duration_since(time).ok())
            .is_some_and(|age| age < INTERVAL)
    {
        return Cache::Reuse;
    }
    Cache::Refresh
}

pub fn transient_http(status: u16, retry_after: Option<Duration>) -> bool {
    matches!(status, 408 | 429 | 500..=599) || (status == 403 && retry_after.is_some())
}

pub fn retry_after(
    value: &str,
    now: SystemTime,
    parse_date: impl FnOnce(&str) -> Option<SystemTime>,
) -> Option<Duration> {
    let value = value.trim();
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let delay = Duration::from_secs(value.parse().ok()?);
        now.checked_add(delay)?;
        return Some(delay);
    }
    parse_date(value)?.duration_since(now).ok()
}

pub fn classify_io(kind: ErrorKind) -> (&'static str, bool) {
    match kind {
        ErrorKind::TimedOut => ("timeout", true),
        ErrorKind::ConnectionReset => ("connectionReset", true),
        ErrorKind::ConnectionRefused
        | ErrorKind::ConnectionAborted
        | ErrorKind::NetworkUnreachable
        | ErrorKind::HostUnreachable
        | ErrorKind::NetworkDown
        | ErrorKind::BrokenPipe
        | ErrorKind::UnexpectedEof => ("connection", true),
        _ => ("io", false),
    }
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct MetadataRecord {
    pub attempted: Option<SystemTime>,
    pub succeeded: Option<SystemTime>,
    pub retry_at: Option<SystemTime>,
    pub status: Option<u16>,
    #[serde(default)]
    pub transient: bool,
    pub failure: Option<String>,
    pub etag: Option<String>,
    pub body: Option<String>,
}

impl MetadataRecord {
    pub fn begin(&mut self, now: SystemTime) {
        self.attempted = Some(now);
        self.retry_at = None;
        self.status = None;
        self.transient = false;
        self.failure = Some("The previous release check did not finish".to_owned());
    }

    pub fn confirm_unchanged(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.body.is_some() && self.etag.is_some(),
            "GitHub reported unchanged metadata without a previous response"
        );
        Ok(())
    }
}

pub enum MetadataSource {
    Upstream,
    Manifest,
    Integration,
    Publication,
}

impl MetadataSource {
    pub fn classify(url: &str, upstream: &str) -> Self {
        if url == upstream {
            Self::Upstream
        } else if url.ends_with("/manifest.json") {
            Self::Manifest
        } else if url.ends_with("/status.json") {
            Self::Integration
        } else {
            Self::Publication
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Upstream => "upstream",
            Self::Manifest => "manifest",
            Self::Integration => "integration",
            Self::Publication => "publication",
        }
    }

    pub fn validate(&self, body: &str, tag_prefix: &str) -> anyhow::Result<()> {
        use anyhow::Context;
        match self {
            Self::Manifest => {
                let manifest: crate::Manifest =
                    serde_json::from_str(body).context("Invalid fork manifest")?;
                manifest.validate()?;
            }
            Self::Upstream => {
                crate::stable(
                    body.strip_prefix(tag_prefix)
                        .context("Invalid OpenAI release redirect")?,
                )?;
            }
            Self::Integration => {
                serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(body)
                    .context("Invalid integration status")?;
            }
            Self::Publication => {}
        }
        Ok(())
    }
}
