use codex_backend_client::RequestError;
use codex_http_client::HttpError;
use std::time::Duration;
use tokio::time::Instant;

const MAX_DELAY: Duration = Duration::from_secs(15);

pub(super) struct Retry {
    deadline: Instant,
    delay: Duration,
}

impl Retry {
    pub(super) fn next(previous: Option<Self>, now: Instant) -> Self {
        let delay = previous.map_or(Duration::from_secs(1), |retry| {
            (retry.delay * 2).min(MAX_DELAY)
        });
        Self {
            deadline: now + delay,
            delay,
        }
    }

    pub(super) fn retain(&self, now: Instant) -> bool {
        now < self.deadline + MAX_DELAY
    }

    pub(super) fn remaining(&self, now: Instant) -> Option<u64> {
        (self.deadline > now).then(|| (self.deadline - now).as_nanos().div_ceil(1_000_000) as u64)
    }

    pub(super) fn delay_ms(&self) -> u64 {
        self.delay.as_millis() as u64
    }
}
pub(super) fn temporary_connection_failure(error: &RequestError) -> bool {
    let RequestError::Other(source) = error else {
        return false;
    };
    let Some(error) = source.downcast_ref::<HttpError>() else {
        return false;
    };
    // TLS and proxy authentication failures can also report a connection error.
    error.is_timeout() || (error.is_connect() && error.failure_class().is_none())
}
