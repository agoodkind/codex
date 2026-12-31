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
