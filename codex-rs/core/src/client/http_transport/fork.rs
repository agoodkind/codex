//! [ag] Fork additions to `http_transport`.

use super::*;
use codex_http_client::HttpTransport;
use codex_http_client::Request;
use codex_http_client::Response;
use codex_http_client::StreamResponse;
use codex_http_client::TransportError;
use codex_protocol::protocol::Event;
use codex_protocol::protocol::EventMsg;

/// [ag] Observe each HTTP attempt before the retry policy can consume a 429 response.
pub(in crate::client) struct ProviderLimitTransport<'a, T> {
    pub(in crate::client) inner: T,
    pub(in crate::client) sender: Option<&'a Sender<Event>>,
    pub(in crate::client) provider: Option<&'a str>,
    pub(in crate::client) model: &'a str,
    pub(in crate::client) turn_id: Option<&'a str>,
}

impl<T: HttpTransport> HttpTransport for ProviderLimitTransport<'_, T> {
    fn without_request_logging(self) -> Self {
        Self {
            inner: self.inner.without_request_logging(),
            ..self
        }
    }

    async fn execute(&self, req: Request) -> std::result::Result<Response, TransportError> {
        self.inner.execute(req).await
    }

    async fn stream(&self, req: Request) -> std::result::Result<StreamResponse, TransportError> {
        let result = self.inner.stream(req).await;
        let (Some(sender), Some(provider), Some(turn_id)) =
            (self.sender, self.provider, self.turn_id)
        else {
            return result;
        };
        let headers = match &result {
            Ok(response) => &response.headers,
            Err(TransportError::Http {
                status: http::StatusCode::TOO_MANY_REQUESTS,
                headers: Some(headers),
                ..
            }) => headers,
            _ => return result,
        };
        if let Some(limits) = codex_api::parse_provider_rate_limits(
            headers,
            provider,
            self.model,
            chrono::Utc::now().timestamp_millis(),
        ) {
            let _ = sender.try_send(Event {
                id: turn_id.to_owned(),
                msg: EventMsg::ProviderRateLimits(limits),
            });
        }
        result
    }
}
