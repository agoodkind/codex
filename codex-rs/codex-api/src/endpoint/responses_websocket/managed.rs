//! [ag] Keep the transport in a private worker and the Responses parser in the daemon.

use super::*;

#[derive(Clone, serde::Serialize, Deserialize)]
pub enum Packet {
    Text(String),
    Binary(Vec<u8>),
    Close(Option<(u16, String)>),
    Failed(String),
}

impl Packet {
    pub fn len_bytes(&self) -> usize {
        match self {
            Self::Text(text) | Self::Failed(text) => text.len(),
            Self::Binary(bytes) => bytes.len(),
            Self::Close(frame) => frame.as_ref().map_or(0, |(_, reason)| reason.len()),
        }
    }
}

pub struct Upstream(WsStream);

impl Upstream {
    pub async fn open(
        factory: &HttpClientFactory,
        url: Url,
        headers: HeaderMap,
    ) -> Result<(Self, HeaderMap), ApiError> {
        let connector = WebSocketConnector::new(factory)
            .map_err(|err| ApiError::Stream(format!("failed to configure websocket TLS: {err}")))?;
        let (stream, response, _, _) = connect_websocket(url, headers, &connector, None)
            .await
            .map_err(|failure| *failure.error)?;
        Ok((Self(stream), response.into_parts().0.headers))
    }

    pub async fn send(&mut self, text: String, timeout: Duration) -> Result<(), ApiError> {
        let mut result = self
            .0
            .queue_request(
                WsRequestText {
                    text: text.into(),
                    private: true,
                },
                timeout,
            )
            .await?;
        WsSendOutcome::receive(&mut result).await?.into_result()
    }

    pub async fn read(&mut self) -> Packet {
        match self.0.next().await {
            Some(Ok(Message::Text(text))) => Packet::Text(text.to_string()),
            Some(Ok(Message::Binary(bytes))) => Packet::Binary(bytes.to_vec()),
            Some(Ok(Message::Close(frame))) => {
                Packet::Close(frame.map(|frame| (frame.code.into(), frame.reason.to_string())))
            }
            Some(Err(error)) => Packet::Failed(error.to_string()),
            _ => Packet::Failed("WebSocket disconnected".into()),
        }
    }
}

pub struct Write(WsCommand);

impl Write {
    pub fn text(&self) -> &str {
        self.0.request.text.as_str()
    }
    pub fn remaining(&self) -> Duration {
        self.0.deadline.saturating_duration_since(Instant::now())
    }
    pub fn finish(self, error: Option<String>) {
        let outcome = match error {
            Some(error) => WsSendOutcome::Interrupted(ApiError::Stream(error)),
            None => WsSendOutcome::Flushed,
        };
        let _ = self.0.tx_result.send(outcome);
    }
}

pub struct Bridge {
    commands: mpsc::Receiver<WsCommand>,
    messages: mpsc::UnboundedSender<Result<Message, WsError>>,
}

impl Bridge {
    pub async fn next_write(&mut self) -> Option<Write> {
        self.commands.recv().await.map(Write)
    }

    pub fn deliver(&self, packet: Packet) -> bool {
        let message = match packet {
            Packet::Text(text) => Ok(Message::Text(text.into())),
            Packet::Binary(data) => Ok(Message::Binary(data.into())),
            Packet::Close(frame) => Ok(Message::Close(frame.map(|(code, reason)| CloseFrame {
                code: code.into(),
                reason: reason.into(),
            }))),
            Packet::Failed(error) => Err(WsError::Io(std::io::Error::other(error))),
        };
        self.messages.send(message).is_ok()
    }
}

impl ResponsesWebsocketClient {
    pub async fn worker_headers(
        &self,
        extra: HeaderMap,
        defaults: HeaderMap,
    ) -> Result<HeaderMap, ApiError> {
        let headers = merge_request_headers(&self.provider.headers, extra, defaults);
        Ok(self.auth.apply_auth_headers(headers).await?)
    }

    pub fn worker_connection<F: Future<Output = ()> + Send + 'static>(
        &self,
        headers: HeaderMap,
        uses_url_host: bool,
        telemetry: Option<Arc<dyn WebsocketTelemetry>>,
        run: impl FnOnce(Bridge) -> F,
    ) -> ResponsesWebsocketConnection {
        let (tx_command, commands) = mpsc::channel(32);
        let (messages, rx_message) = mpsc::unbounded_channel();
        let value = |key: &'static str| headers.get(key)?.to_str().ok().map(str::to_owned);
        let stream = WsStream {
            max_message_bytes: value(X_CODEX_WEBSOCKET_MAX_MESSAGE_BYTES_HEADER)
                .and_then(|v| v.parse().ok()),
            routing_affinity: None,
            handshake_models_etag: value(X_MODELS_ETAG_HEADER),
            tx_command,
            rx_message,
            pump_task: tokio::spawn(run(Bridge { commands, messages })),
        };
        ResponsesWebsocketConnection::new(
            stream,
            self.provider.stream_idle_timeout,
            headers.contains_key(X_REASONING_INCLUDED_HEADER),
            value(OPENAI_MODEL_HEADER),
            uses_url_host,
            telemetry,
        )
    }
}
