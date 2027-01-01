//! [ag] Classify startup failures and calculate the remaining handshake budget.

use super::HandshakeError;
use super::RmcpClient;
use anyhow::Result;
use anyhow::anyhow;
use codex_exec_server::ExecServerError;
use rmcp::service::ClientInitializeError;
use rmcp::transport::streamable_http_client::StreamableHttpError;
use std::time::Duration;
use std::time::Instant;

use crate::http_client_adapter::StreamableHttpClientAdapterError;

pub(super) const JSON_RPC_INTERNAL_ERROR_CODE: i64 = -32603;

impl RmcpClient {
    /// Only retry explicit transient rejections before a session was established.
    pub fn is_transient_http_initialize_error(error: &anyhow::Error) -> bool {
        error.downcast_ref::<HandshakeError>().is_some_and(|error| {
            matches!(error.status, Some(408 | 429 | 500 | 502 | 503 | 504))
                && matches!(
                    handshake_http_error(&error.source),
                    Some(("send initialize request" | "send discover request", _))
                )
        })
    }

    pub(super) fn is_retryable_initialize_error(error: &anyhow::Error) -> bool {
        error.chain().any(|source| {
            source
                .downcast_ref::<HandshakeError>()
                .is_some_and(|error| Self::is_retryable_client_initialize_error(&error.source))
                || source
                    .downcast_ref::<ClientInitializeError>()
                    .is_some_and(Self::is_retryable_client_initialize_error)
        })
    }

    pub(in crate::rmcp_client) fn is_retryable_client_initialize_error(
        error: &ClientInitializeError,
    ) -> bool {
        match handshake_http_error(error) {
            Some(("send initialize request" | "send discover request", error)) => {
                Self::is_retryable_streamable_http_error(error)
            }
            Some(("send initialized notification", error)) => {
                matches!(error, StreamableHttpError::TransportChannelClosed)
                    || Self::is_retryable_streamable_http_error(error)
            }
            _ => false,
        }
    }

    pub(in crate::rmcp_client) fn is_retryable_streamable_http_error(
        error: &StreamableHttpError<StreamableHttpClientAdapterError>,
    ) -> bool {
        match error {
            StreamableHttpError::Client(StreamableHttpClientAdapterError::Auth(
                codex_api::AuthError::Transient(_),
            )) => true,
            StreamableHttpError::Client(
                StreamableHttpClientAdapterError::HttpRequest(error)
                | StreamableHttpClientAdapterError::HandshakeHttpRequest(error),
            ) => match error {
                ExecServerError::HttpRequest(_) => true,
                ExecServerError::Server { code, message } => {
                    *code == JSON_RPC_INTERNAL_ERROR_CODE
                        && message.starts_with("http/request failed:")
                }
                ExecServerError::Protocol(message) => {
                    message.starts_with("http response stream `") && message.contains("` failed:")
                }
                _ => false,
            },
            StreamableHttpError::Client(StreamableHttpClientAdapterError::HttpStatus {
                retryable,
                ..
            }) => *retryable,
            StreamableHttpError::AuthRequired(_)
            | StreamableHttpError::InsufficientScope(_)
            | StreamableHttpError::SessionExpired
            | StreamableHttpError::UnexpectedContentType(_)
            | StreamableHttpError::ServerDoesNotSupportSse
            | StreamableHttpError::Deserialize(_)
            | StreamableHttpError::Client(StreamableHttpClientAdapterError::Auth(
                codex_api::AuthError::Build(_),
            ))
            | StreamableHttpError::Client(StreamableHttpClientAdapterError::SessionExpired404)
            | StreamableHttpError::Client(StreamableHttpClientAdapterError::Header(_)) => false,
            _ => false,
        }
    }
}

// After fallback the initialize failure determines whether to retry.
fn handshake_http_error(
    mut error: &ClientInitializeError,
) -> Option<(&str, &StreamableHttpError<StreamableHttpClientAdapterError>)> {
    while let ClientInitializeError::LegacyFallbackFailed { fallback, .. } = error {
        error = fallback;
    }
    let ClientInitializeError::TransportError { error, context } = error else {
        return None;
    };
    Some((context, error.error.downcast_ref()?))
}

pub(super) fn remaining_initialize_timeout(
    timeout: Option<Duration>,
    deadline: Option<Instant>,
    now: Instant,
) -> Result<Option<Duration>> {
    let Some(deadline) = deadline else {
        return Ok(None);
    };
    let remaining = deadline.saturating_duration_since(now);
    if remaining.is_zero() {
        Err(initialize_timeout_error(timeout, remaining))
    } else {
        Ok(Some(remaining))
    }
}

pub(super) fn initialize_timeout_error(
    timeout: Option<Duration>,
    fallback: Duration,
) -> anyhow::Error {
    let duration = timeout.unwrap_or(fallback);
    anyhow!("timed out handshaking with MCP server after {duration:?}")
}
