//! [ag] Classify release checks without retaining response contents or request URLs.

use std::fmt;
use std::io::ErrorKind;
use std::time::Duration;
use std::time::SystemTime;
use ureq::Error;
use ureq::Timeout;
use ureq::http::Response;
use ureq::http::header::RETRY_AFTER;
use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::resolver::ResolvedSocketAddrs;
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::NextTimeout;

// The default resolver also returns generic I/O errors for failed system lookups.
// Classify them here while we still know which operation failed.
#[derive(Debug)]
pub(super) struct ReleaseResolver;

impl Resolver for ReleaseResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, Error> {
        DefaultResolver::default()
            .resolve(uri, config, timeout)
            .map_err(|error| match error {
                Error::Timeout(_) => Error::Timeout(Timeout::Resolve),
                Error::Io(error) if error.kind() == ErrorKind::TimedOut => {
                    Error::Timeout(Timeout::Resolve)
                }
                Error::Io(_) => Error::HostNotFound,
                other => other,
            })
    }
}

#[derive(Debug)]
pub(crate) struct RequestFailure {
    pub(crate) kind: &'static str,
    pub(crate) status: Option<u16>,
    pub(crate) retry_after: Option<Duration>,
    pub(crate) transient: bool,
}

impl fmt::Display for RequestFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "The release server rejected the request (HTTP {status})"),
            None => write!(f, "The release request failed ({})", self.kind),
        }
    }
}

impl std::error::Error for RequestFailure {}

impl RequestFailure {
    pub(super) fn check<T>(response: Response<T>, now: SystemTime) -> Result<Response<T>, Self> {
        let status = response.status();
        if status.is_client_error() || status.is_server_error() {
            let delay = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| retry_after(value, now));
            return Err(Self::http(status.as_u16(), delay));
        }
        Ok(response)
    }

    fn http(status: u16, retry_after: Option<Duration>) -> Self {
        Self {
            kind: "http",
            status: Some(status),
            retry_after,
            transient: matches!(status, 408 | 429 | 500..=599)
                || (status == 403 && retry_after.is_some()),
        }
    }
}

fn retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        let delay = Duration::from_secs(value.parse().ok()?);
        now.checked_add(delay)?;
        return Some(delay);
    }
    httpdate::parse_http_date(value)
        .ok()?
        .duration_since(now)
        .ok()
}

impl From<Error> for RequestFailure {
    fn from(error: Error) -> Self {
        let (kind, transient) = match error {
            Error::Timeout(Timeout::Connect) => ("connectTimeout", true),
            Error::Timeout(Timeout::Resolve) => ("dnsTimeout", true),
            Error::Timeout(_) => ("timeout", true),
            Error::HostNotFound => ("dns", true),
            Error::ConnectionFailed => ("connection", true),
            Error::Io(error) => match error.kind() {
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
            },
            Error::Tls(_)
            | Error::TlsRequired
            | Error::NativeTls(_)
            | Error::Pem(_)
            | Error::Der(_) => ("tls", false),
            Error::BodyExceedsLimit(_) => ("responseTooLarge", false),
            Error::StatusCode(status) => return Self::http(status, None),
            _ => ("request", false),
        };
        Self {
            kind,
            status: None,
            retry_after: None,
            transient,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    use pretty_assertions::assert_eq;
    use std::time::UNIX_EPOCH;

    #[test]
    fn ag_release_check_classifies_transport_errors() -> anyhow::Result<()> {
        for (error, kind, transient) in [
            (Error::Timeout(Timeout::Global), "timeout", true),
            (Error::Timeout(Timeout::Connect), "connectTimeout", true),
            (Error::Timeout(Timeout::Resolve), "dnsTimeout", true),
            (Error::HostNotFound, "dns", true),
            (
                Error::Io(ErrorKind::ConnectionReset.into()),
                "connectionReset",
                true,
            ),
            (Error::Tls("private certificate details"), "tls", false),
            (Error::BadUri("private URL".into()), "request", false),
        ] {
            let error = anyhow::Error::new(RequestFailure::from(error)).context("release check");
            let failure = error
                .downcast_ref::<RequestFailure>()
                .context("Missing typed failure")?;
            assert_eq!((failure.kind, failure.transient), (kind, transient));
            assert!(!format!("{error:#}").contains("private"));
        }
        Ok(())
    }

    #[test]
    fn ag_release_check_honors_retry_after() -> anyhow::Result<()> {
        for (status, value, transient) in [
            (429, "90", true),
            (503, "Thu, 01 Jan 1970 00:01:30 GMT", true),
            (408, "90", true),
            (403, "90", true),
            (404, "90", false),
        ] {
            let response = Response::builder()
                .status(status)
                .header(RETRY_AFTER, value)
                .body("private response")?;
            let failure = RequestFailure::check(response, UNIX_EPOCH)
                .err()
                .context("Expected failed response")?;
            assert_eq!(failure.kind, "http");
            assert_eq!(failure.transient, transient);
            assert_eq!(failure.status, Some(status));
            assert_eq!(failure.retry_after, Some(Duration::from_secs(90)));
            assert!(!failure.to_string().contains("private"));
        }
        Ok(())
    }

    #[test]
    fn ag_release_check_rejects_invalid_retry_after() -> anyhow::Result<()> {
        let now = UNIX_EPOCH + Duration::from_secs(60);
        for value in [
            "-3",
            "+9",
            "18446744073709551615",
            "invalid",
            "Thu, 01 Jan 1970 00:00:01 GMT",
        ] {
            let response = Response::builder()
                .status(403)
                .header(RETRY_AFTER, value)
                .body(())?;
            let failure = RequestFailure::check(response, now)
                .err()
                .context("Expected failed response")?;
            assert_eq!(failure.retry_after, None);
            assert!(!failure.transient);
        }
        Ok(())
    }
}
