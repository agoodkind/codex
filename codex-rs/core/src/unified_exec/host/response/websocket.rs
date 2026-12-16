//! [ag] Keep an authenticated Responses WebSocket open while successive daemons replay its first response.

use super::super::guard;
use super::*;
use codex_api::managed_websocket::{Bridge, Packet, Upstream, Write};
use codex_api::{
    ApiError, ResponsesWebsocketClient, ResponsesWebsocketConnection, WebsocketTelemetry,
};
use std::collections::VecDeque;
use url::Url;

#[derive(Serialize, Deserialize)]
pub(in crate::unified_exec::host) struct Launch {
    route: Route,
    turn: String,
    url: String,
    headers: Headers,
}

#[derive(Serialize, Deserialize)]
enum Handshake {
    Ready(Ticket, bool, Headers),
    Http(u16, Headers, Option<String>),
    Failed(String),
}

#[derive(Serialize, Deserialize)]
enum Control {
    Write(String, Duration),
    Read,
    Stop,
}

#[derive(Serialize, Deserialize)]
enum Reply {
    Written(Option<String>),
    Message(Packet),
}

fn error(e: impl std::fmt::Display) -> ApiError {
    ApiError::Stream(format!("Cannot attach the WebSocket worker: {e}"))
}

pub(crate) async fn connect(
    client: &ResponsesWebsocketClient,
    factory: &HttpClientFactory,
    url: Url,
    turn: Option<&str>,
    headers: &HeaderMap,
    defaults: &HeaderMap,
    telemetry: Option<Arc<dyn WebsocketTelemetry>>,
) -> Result<Option<ResponsesWebsocketConnection>, ApiError> {
    let Ok(state) = ACTIVE.try_with(Arc::clone) else {
        return Ok(None);
    };
    let resume = recovering_websocket();
    let policy = factory.network_policy();
    let route = Route {
        system: factory.outbound_proxy_policy() == OutboundProxyPolicy::RespectSystemProxy,
        sensitive: factory.protects_sensitive_headers(),
        fallback: factory.allows_system_proxy_fallback(),
        reject_redirects: true,
    };
    let eligible = state.managed.load(Ordering::Acquire)
        && worker_enabled()
        && !url
            .host_str()
            .is_some_and(codex_http_client::is_allowed_chatgpt_host)
        && route.factory().with_network_policy(policy.clone()) == *factory;
    let (true, Some(turn), Ok(permit)) = (eligible, turn, policy.acquire_for_unsupported_sdk())
    else {
        return if resume {
            Err(error("The WebSocket route changed"))
        } else {
            Ok(None)
        };
    };
    let mut link = if resume {
        let ticket = state
            .snapshot()
            .ok_or_else(|| error("Missing socket ticket"))?;
        if ticket.turn != turn {
            return Err(error("Wrong WebSocket turn"));
        }
        state.register(policy).await.map_err(error)?;
        let mut link = Link::new(UnixStream::connect(&ticket.path).await.map_err(error)?);
        send(&mut link.writer, &(ticket.nonce, url.as_str(), &route))
            .await
            .map_err(error)?;
        link
    } else {
        let headers = client
            .worker_headers(headers.clone(), defaults.clone())
            .await?;
        let mut link = start_response_worker().map_err(error)?;
        let launch = Launch {
            route,
            turn: turn.into(),
            url: url.to_string(),
            headers: encode(&headers),
        };
        send(&mut link.writer, &Backend::Websocket(Box::new(launch)))
            .await
            .map_err(error)?;
        guard::authorize(&mut link, permit).await.map_err(error)?;
        link
    };
    let (ticket, uses_url_host, headers) = match receive::<Handshake>(&mut link.reader)
        .await
        .map_err(error)?
    {
        Handshake::Ready(ticket, host, headers) => (ticket, host, decode(headers).map_err(error)?),
        Handshake::Http(status, headers, body) => {
            let headers = decode(headers).map_err(error)?;
            return Err(ApiError::Transport(TransportError::Http {
                status: StatusCode::from_u16(status).map_err(error)?,
                url: Some(url.to_string()),
                retry_after: RetryAfter::from_headers(&headers),
                headers: Some(headers),
                body,
            }));
        }
        Handshake::Failed(message) => return Err(ApiError::Stream(message)),
    };
    *state
        .ticket
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ticket);
    state.recovering.store(false, Ordering::Release);
    state.resumable.store(true, Ordering::Release);
    let consumer = SocketConsumer { link, state };
    Ok(Some(client.worker_connection(
        headers,
        uses_url_host,
        telemetry,
        move |bridge| consumer.run(bridge),
    )))
}

struct SocketConsumer {
    link: Link,
    state: Arc<Sampling>,
}

impl Drop for SocketConsumer {
    fn drop(&mut self) {
        self.state.resumable.store(false, Ordering::Release);
        if !self.state.detached.load(Ordering::Acquire) {
            let _ = self.link.writer.as_ref().try_write(b"\"Stop\"\n");
        }
    }
}

impl SocketConsumer {
    async fn run(mut self, mut bridge: Bridge) {
        if let Err(e) = self.forward(&mut bridge).await {
            bridge.deliver(Packet::Failed(e.to_string()));
        }
    }

    async fn forward(&mut self, bridge: &mut Bridge) -> Result<()> {
        let mut waiting = VecDeque::<Write>::new();
        let mut received = 0usize;
        loop {
            tokio::select! {
                write = bridge.next_write() => {
                    let Some(write) = write else {return Ok(())};
                    send(&mut self.link.writer,&Control::Write(write.text().to_owned(),write.remaining())).await?;
                    waiting.push_back(write);
                }
                message = receive::<Reply>(&mut self.link.reader) => match message? {
                    Reply::Written(error) => waiting.pop_front().context("Unexpected WebSocket send receipt")?.finish(error),
                    Reply::Message(packet) => {
                        received += size(&packet);
                        if received > MAX_PREFIX {
                            self.state.resumable.store(false,Ordering::Release);
                        }
                        if !bridge.deliver(packet) {return Ok(())}
                        send(&mut self.link.writer,&Control::Read).await?;
                    }
                }
            }
        }
    }
}

fn size(packet: &Packet) -> usize {
    packet.len_bytes() + std::mem::size_of::<Packet>()
}

pub(in crate::unified_exec::host) async fn serve(mut link: Link, launch: Launch) -> Result<()> {
    let watch = guard::Watch::start(&mut link).await?;
    let permission = watch.guard.clone();
    tokio::select! {
        biased;
        () = watch.revoked() => anyhow::bail!("WebSocket lost network permission"),
        result = request(link, launch, permission) => result,
    }
}

async fn request(mut link: Link, launch: Launch, guard: guard::Guard) -> Result<()> {
    let headers = decode(launch.headers)?;
    let uses_url_host = !headers.contains_key(http::header::HOST);
    let factory = launch.route.factory();
    let result = tokio::select! {
        _ = link.reader.next_line() => return Ok(()),
        result = Upstream::open(&factory, Url::parse(&launch.url)?, headers) => result,
    };
    let (socket, headers) = match result {
        Ok(open) => open,
        Err(ApiError::Transport(TransportError::Http {
            status,
            headers,
            body,
            ..
        })) => {
            return send(
                &mut link.writer,
                &Handshake::Http(status.as_u16(), encode(&headers.unwrap_or_default()), body),
            )
            .await;
        }
        Err(err) => return send(&mut link.writer, &Handshake::Failed(err.to_string())).await,
    };
    let directory = tempfile::Builder::new()
        .prefix("cw-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let path = directory.path().join("io");
    let listener = UnixListener::bind(&path)?;
    let mut ticket = Ticket {
        path,
        turn: launch.turn,
        nonce: Uuid::new_v4(),
        delivered: 0,
        websocket: true,
        guard: Some(guard),
    };
    let mut owner = Owner {
        socket,
        created: false,
        prefix: Vec::new(),
        pending: None,
        bytes: 0,
    };
    loop {
        send(
            &mut link.writer,
            &Handshake::Ready(ticket.clone(), uses_url_host, encode(&headers)),
        )
        .await?;
        if owner.exchange(&mut link).await.is_ok() {
            return Ok(());
        }
        drop(link);
        ensure!(
            owner.bytes <= MAX_PREFIX,
            "WebSocket prefix exceeded its limit"
        );
        link = timeout(super::super::ATTACH_WINDOW, async {
            loop {
                let (stream, _) = listener.accept().await?;
                let mut next = Link::new(stream);
                if let Ok(Ok((id, url, route))) = timeout(
                    Duration::from_secs(3),
                    receive::<(Uuid, String, Route)>(&mut next.reader),
                )
                .await
                    && id == ticket.nonce
                    && url == launch.url
                    && route == launch.route
                {
                    return anyhow::Ok(next);
                }
            }
        })
        .await
        .context("WebSocket owner disconnected")??;
        ticket.nonce = Uuid::new_v4();
    }
}

struct Owner {
    socket: Upstream,
    created: bool,
    prefix: Vec<Packet>,
    pending: Option<Packet>,
    bytes: usize,
}

impl Owner {
    async fn exchange(&mut self, link: &mut Link) -> Result<()> {
        let mut starting = true;
        let mut cursor = 0;
        let mut awaiting = false;
        loop {
            if !starting
                && !awaiting
                && let Some(packet) = self.prefix.get(cursor).or(self.pending.as_ref())
            {
                send(&mut link.writer, &Reply::Message(packet.clone())).await?;
                awaiting = true;
            }
            tokio::select! {
                control = receive::<Control>(&mut link.reader) => match control? {
                    Control::Stop => return Ok(()),
                    Control::Write(text, timeout) => {
                        // Each replacement reconstructs its parser with the same response.create.
                        // Only the first owner sends that request to the provider.
                        if !(starting && self.created) {
                            if let Err(error) = self.socket.send(text, timeout).await {
                                let _ = send(&mut link.writer, &Reply::Written(Some(error.to_string()))).await;
                                return Ok(());
                            }
                            self.created = true;
                        }
                        starting = false;
                        send(&mut link.writer, &Reply::Written(None)).await?;
                    }
                    Control::Read => {
                        ensure!(awaiting, "Unexpected WebSocket frame receipt");
                        awaiting = false;
                        if cursor < self.prefix.len() {cursor+=1;continue;}
                        let packet = self.pending.take().context("Missing WebSocket frame")?;
                        let closed = matches!(packet, Packet::Close(_) | Packet::Failed(_));
                        if self.bytes <= MAX_PREFIX {
                            self.bytes += size(&packet);
                            if self.bytes <= MAX_PREFIX {
                                self.prefix.push(packet);
                                cursor += 1;
                            } else {
                                self.prefix.clear();
                                cursor = 0;
                            }
                        }
                        if closed {return Ok(())}
                    }
                },
                packet = self.socket.read(), if !starting && !awaiting => self.pending = Some(packet),
            }
        }
    }
}
