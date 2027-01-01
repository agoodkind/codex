use super::*;

// Only a busy initialize retries on the same socket. If it then closes, that
// wait already spaced this connection from the next registry lookup.
pub(in crate::client) fn reconnect_immediately(
    error: &ExecServerError,
    attempt_before_resume: u32,
    attempt_after_resume: u32,
) -> bool {
    matches!(error, ExecServerError::Closed) && attempt_after_resume != attempt_before_resume
}

pub(crate) fn is_retryable_recovery_error(error: &ExecServerError) -> bool {
    if error.application_network_policy_denial().is_some() {
        return false;
    }
    if let ExecServerError::ConnectionAttempt(error) = error {
        return is_retryable_recovery_error(error.as_ref());
    }
    is_transport_closed_error(error)
        || matches!(
            error,
            ExecServerError::ProvisioningFailed(_)
                | ExecServerError::WebSocketConnectTimeout { .. }
                | ExecServerError::WebSocketConnect { .. }
                | ExecServerError::InitializeTimedOut { .. }
        )
        || is_retryable_registry_error(error)
        || matches!(
            error,
            ExecServerError::Server { code, .. }
                if *code == SESSION_ALREADY_ATTACHED_ERROR_CODE
        )
}

pub(crate) fn is_retryable_registry_error(error: &ExecServerError) -> bool {
    matches!(
        error,
        ExecServerError::EnvironmentRegistryRequest(error)
            if error.is_connect()
                || error.is_timeout()
                || error.is_body()
                || matches!(
                    error,
                    codex_http_client::RouteAwareRequestError::Request(error)
                        if error.is_decode()
                )
    ) || matches!(
        error,
        ExecServerError::EnvironmentRegistryHttp { status, .. }
            if status.is_server_error()
                || *status == http::StatusCode::REQUEST_TIMEOUT
                || *status == http::StatusCode::TOO_MANY_REQUESTS
    ) || is_environment_offline_error(error)
}

pub(crate) fn is_environment_offline_error(error: &ExecServerError) -> bool {
    matches!(
        error,
        ExecServerError::EnvironmentRegistryHttp { status, code, .. }
            if *status == http::StatusCode::CONFLICT
                && code.as_deref() == Some("environment_offline")
    )
}

pub(crate) fn registry_recovery_retry_delay(retry_key: &str, attempt: u32) -> Duration {
    let multiplier = 1_u32.checked_shl(attempt.min(4)).unwrap_or(u32::MAX);
    let base_delay = REGISTRY_RECOVERY_INITIAL_RETRY_INTERVAL
        .saturating_mul(multiplier)
        .min(REGISTRY_RECOVERY_MAX_RETRY_INTERVAL);
    let base_millis = base_delay.as_millis() as u64;
    let mut hasher = DefaultHasher::new();
    retry_key.hash(&mut hasher);
    attempt.hash(&mut hasher);

    Duration::from_millis(base_millis + hasher.finish() % (base_millis / 2 + 1))
}
pub(super) fn first_missing_seq(events: &OrderedSessionEvents, target_seq: u64) -> u64 {
    let mut expected = events.last_published_seq.saturating_add(1);
    for seq in events
        .pending
        .range(expected..=target_seq)
        .map(|(seq, _)| *seq)
    {
        if seq != expected {
            break;
        }
        expected = expected.saturating_add(1);
    }
    expected
}
