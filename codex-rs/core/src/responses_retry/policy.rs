//! [ag] Select connection retry behavior and decide whether to report a reconnect.

use codex_protocol::error::CodexErr;
use codex_protocol::error::CodexErrorDetails;
use http::StatusCode;
use std::time::Duration;

const LONG_RETRY_WAIT: Duration = Duration::from_secs(10);

#[derive(PartialEq, Eq)]
pub(super) enum Notice {
    Quiet,
    Reconnect,
    TypedOverload,
}

pub(super) fn notice(
    error: &CodexErr,
    delay: Duration,
    retry_count: u64,
    websocket_enabled: impl FnOnce() -> bool,
    debug: bool,
) -> Notice {
    let first_websocket_retry = retry_count == 1 && websocket_enabled();
    let long_first_wait =
        first_websocket_retry && should_report_first_websocket_retry(error, delay);
    if long_first_wait && matches!(error.details(), CodexErrorDetails::ServerOverloaded) {
        Notice::TypedOverload
    } else if !first_websocket_retry || long_first_wait || debug {
        Notice::Reconnect
    } else {
        Notice::Quiet
    }
}

pub(super) fn unbounded_connection_retries(
    enabled: bool,
    post_turn: bool,
    error: &CodexErr,
    internal: impl FnOnce() -> bool,
    bedrock: impl FnOnce() -> bool,
) -> bool {
    enabled
        && !post_turn
        && matches!(error.details(), CodexErrorDetails::ConnectionFailed(_))
        && !internal()
        && !bedrock()
}

fn should_report_first_websocket_retry(err: &CodexErr, delay: Duration) -> bool {
    err.retry_after().is_some()
        && delay >= LONG_RETRY_WAIT
        && match err.details() {
            CodexErrorDetails::ServerOverloaded => true,
            CodexErrorDetails::RetryLimit(limit) => limit.status == StatusCode::TOO_MANY_REQUESTS,
            _ => false,
        }
}

#[cfg(test)]
mod tests;
