//! [ag] Keep one HTTP response open while its turn changes servers.
use super::{Backend, Link, receive, send, spawn_worker};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use codex_client::{
    HttpTransport, Request, RequestBody, ReqwestTransport, Response, RetryAfter, StreamResponse,
    TransportError,
};
use codex_http_client::{ClientRouteClass, HttpClientFactory, OutboundProxyPolicy};
use codex_login::default_client::{ClientRedirectPolicy, create_client_for_route};
use futures::StreamExt;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::time::timeout;
use uuid::Uuid;

const MAX_PREFIX: usize = 4 * 1024 * 1024;

pub(crate) mod websocket;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Route {
    system: bool,
    sensitive: bool,
    fallback: bool,
    reject_redirects: bool,
}

impl Route {
    fn factory(&self) -> HttpClientFactory {
        let mut factory = HttpClientFactory::new(if self.system {
            OutboundProxyPolicy::RespectSystemProxy
        } else {
            OutboundProxyPolicy::ReqwestDefault
        });
        if self.sensitive {
            factory = factory.with_sensitive_header_protection();
        }
        if self.fallback {
            factory = factory.with_system_proxy_fallback();
        }
        factory
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Ticket {
    path: PathBuf,
    nonce: Uuid,
    pub(crate) turn: String,
    delivered: usize,
    #[serde(default)]
    websocket: bool,
    guard: Option<super::guard::Guard>,
}

#[derive(Default)]
pub(crate) struct Sampling {
    ticket: Mutex<Option<Ticket>>,
    settlement: tokio::sync::Mutex<()>,

    pub(crate) resumable: AtomicBool,
    pub(crate) detached: AtomicBool,
    recovering: AtomicBool,
    pub(crate) managed: AtomicBool,
    pub(crate) delivered: std::sync::atomic::AtomicUsize,
}

#[derive(Default)]
pub(crate) struct Wake(pub(crate) tokio::sync::Notify);

impl crate::CodexThread {
    pub async fn active_response_snapshot(&self, turn: &str) -> Result<Option<Vec<u8>>> {
        let Some(sampling) = self.current_turn_extension_data::<Sampling>(turn).await else {
            return Ok(None);
        };
        ensure!(
            sampling.detached.load(Ordering::Acquire) && sampling.resumable.load(Ordering::Acquire),
            "Response changed during capture"
        );
        let ticket = sampling.snapshot().context("Missing response worker")?;
        ensure!(ticket.turn == turn, "Response belongs to another turn");
        Ok(Some(serde_json::to_vec(&ticket)?))
    }

    pub async fn restore_response_snapshot(&self, turn: &str, bytes: &[u8]) -> Result<()> {
        let ticket: Ticket = serde_json::from_slice(bytes)?;
        ensure!(ticket.turn == turn, "Response belongs to another turn");
        let sampling = Sampling::restore(ticket);
        sampling
            .register(&self.config().await.application_network_policy)
            .await?;
        ensure!(
            self.thread_extension_data()
                .insert_if(sampling, |current| current.is_none()),
            "Duplicate response worker"
        );
        Ok(())
    }
}

tokio::task_local! {
    pub(crate) static ACTIVE: Arc<Sampling>;
}

impl Sampling {
    pub(crate) async fn register(&self, policy: &codex_http_client::NetworkPolicy) -> Result<()> {
        let guard = self
            .snapshot()
            .and_then(|ticket| ticket.guard)
            .context("Missing worker permission")?;
        guard.register(policy.acquire_for_unsupported_sdk()?).await
    }

    // [ag] The mapper can receive response.completed while the turn awaits a handoff.
    pub(crate) fn reserve_pause(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
        let guard = self.settlement.try_lock().ok()?;
        self.resumable.load(Ordering::Acquire).then_some(guard)
    }

    pub(crate) async fn begin_settlement(&self) -> bool {
        let _guard = self.settlement.lock().await;
        self.resumable.store(false, Ordering::Release);
        !self.detached.load(Ordering::Acquire)
    }

    pub(crate) fn snapshot(&self) -> Option<Ticket> {
        let mut ticket = self
            .ticket
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        ticket.delivered = self.delivered.load(Ordering::Acquire);
        Some(ticket)
    }

    pub(crate) fn restore(ticket: Ticket) -> Self {
        Self {
            delivered: std::sync::atomic::AtomicUsize::new(ticket.delivered),
            ticket: Mutex::new(Some(ticket)),
            recovering: AtomicBool::new(true),
            ..Default::default()
        }
    }
}

pub(crate) fn recovering() -> bool {
    ACTIVE
        .try_with(|s| s.recovering.load(Ordering::Acquire))
        .unwrap_or(false)
}

pub(crate) fn recovering_websocket() -> bool {
    recovering() && ACTIVE.with(|s| s.snapshot().is_some_and(|ticket| ticket.websocket))
}

pub(crate) type Headers = Vec<(String, Vec<u8>, bool)>;

pub(crate) fn encode(headers: &HeaderMap) -> Headers {
    headers
        .iter()
        .map(|(key, v)| {
            (
                key.as_str().to_owned(),
                v.as_bytes().to_vec(),
                v.is_sensitive(),
            )
        })
        .collect()
}

pub(crate) fn decode(headers: Headers) -> Result<HeaderMap> {
    let mut result = HeaderMap::new();
    for (key, bytes, sensitive) in headers {
        let mut value = HeaderValue::from_bytes(&bytes)?;
        value.set_sensitive(sensitive);
        result.append(HeaderName::from_bytes(key.as_bytes())?, value);
    }
    Ok(result)
}

#[derive(Serialize, Deserialize)]
pub(super) struct Launch {
    route: Route,
    turn: String,
    url: String,
    headers: Headers,
    body: Option<String>,
    timeout: Option<Duration>,
    limit: Option<usize>,
}

#[derive(Serialize, Deserialize)]
enum Head {
    Ready(Ticket, u16, Headers),
    Http(u16, Headers, Option<String>),
    Failed(String),
}

#[derive(Serialize, Deserialize)]
enum Frame {
    Data(String),
    End,
    Error(String),
}

pub(crate) struct Transport {
    inner: ReqwestTransport,
    turn: Option<String>,
    route: Option<Route>,
    policy: codex_http_client::NetworkPolicy,
}

impl Transport {
    pub(crate) fn new(
        inner: ReqwestTransport,
        setup: &codex_model_provider::ResolvedProviderRequest,
        turn: Option<String>,
    ) -> Self {
        let factory = &setup.http_client_factory;
        let route = Route {
            system: factory.outbound_proxy_policy() == OutboundProxyPolicy::RespectSystemProxy,
            sensitive: factory.protects_sensitive_headers(),
            fallback: factory.allows_system_proxy_fallback(),
            reject_redirects: setup.redirect_policy == ClientRedirectPolicy::Reject
                || setup
                    .api_provider
                    .headers
                    .contains_key(codex_model_provider::ACCOUNT_ROUTING_HEADER),
        };
        let policy = factory.network_policy().clone();
        let route =
            (route.factory().with_network_policy(policy.clone()) == *factory).then_some(route);
        Self {
            inner,
            turn,
            route,
            policy,
        }
    }
}

impl HttpTransport for Transport {
    async fn execute(&self, req: Request) -> Result<Response, TransportError> {
        self.inner.execute(req).await
    }

    async fn stream(&self, req: Request) -> Result<StreamResponse, TransportError> {
        let Ok(state) = ACTIVE.try_with(Arc::clone) else {
            return self.inner.stream(req).await;
        };
        let resume = state.recovering.load(Ordering::Acquire);
        if !resume && !state.managed.load(Ordering::Acquire) {
            return self.inner.stream(req).await;
        }
        let permit = match self.policy.acquire_for_unsupported_sdk() {
            Ok(permit) => permit,
            Err(error) if resume => return Err(error.into()),
            Err(_) => return self.inner.stream(req).await,
        };
        let mut link = if resume {
            let ticket = state
                .snapshot()
                .ok_or_else(|| TransportError::Build("Missing response ticket".into()))?;
            if ticket.websocket || self.turn.as_ref() != Some(&ticket.turn) || self.route.is_none()
            {
                return Err(TransportError::Build(
                    "Response owner or route changed".into(),
                ));
            }
            state.register(&self.policy).await.map_err(failed)?;
            reconnect(&ticket).await.map_err(failed)?
        } else {
            let (true, Some(route), Some(turn)) =
                (worker_enabled(), self.route.clone(), self.turn.clone())
            else {
                return self.inner.stream(req).await;
            };
            if req.method != Method::POST {
                return self.inner.stream(req).await;
            }
            let Ok(prepared) = req.prepare_body_for_send() else {
                return self.inner.stream(req).await;
            };
            let launch = Launch {
                route,
                turn,
                url: req.url.clone(),
                headers: encode(&prepared.headers),
                body: prepared.body.map(|v| STANDARD.encode(v)),
                timeout: req.timeout,
                limit: req.response_body_limit_bytes,
            };
            let mut link = start_response_worker().map_err(failed)?;
            send(&mut link.writer, &Backend::Response(Box::new(launch)))
                .await
                .map_err(failed)?;
            super::guard::authorize(&mut link, permit)
                .await
                .map_err(failed)?;
            link
        };
        let (ticket, status, headers) =
            match receive::<Head>(&mut link.reader).await.map_err(failed)? {
                Head::Ready(ticket, status, headers) => (ticket, status, headers),
                Head::Failed(message) => return Err(TransportError::Network(message)),
                Head::Http(status, headers, body) => {
                    let headers = decode(headers).map_err(failed)?;
                    return Err(TransportError::Http {
                        status: StatusCode::from_u16(status).map_err(failed)?,
                        url: Some(req.url),
                        retry_after: RetryAfter::from_headers(&headers),
                        headers: Some(headers),
                        body,
                    });
                }
            };
        *state
            .ticket
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ticket);
        state.recovering.store(false, Ordering::Release);
        state.resumable.store(true, Ordering::Release);
        let stream = Consumer {
            link,
            state,
            received: 0,
        };
        let bytes = futures::stream::try_unfold(stream, |mut owner| async move {
            match receive::<Frame>(&mut owner.link.reader)
                .await
                .map_err(failed)?
            {
                Frame::Data(text) => {
                    let data = STANDARD.decode(text).map_err(failed)?;
                    owner.received += data.len();
                    if owner.received > MAX_PREFIX {
                        owner.state.resumable.store(false, Ordering::Release);
                    }
                    send(&mut owner.link.writer, &true).await.map_err(failed)?;
                    Ok(Some((data.into(), owner)))
                }
                Frame::End => Ok(None),
                Frame::Error(message) => Err(TransportError::Network(message)),
            }
        });
        Ok(StreamResponse {
            status: StatusCode::from_u16(status).map_err(failed)?,
            headers: decode(headers).map_err(failed)?,
            bytes: Box::pin(bytes),
        })
    }
}

fn failed(err: impl std::fmt::Display) -> TransportError {
    TransportError::Build(format!("Cannot attach the response worker: {err}"))
}

struct Consumer {
    link: Link,
    state: Arc<Sampling>,
    received: usize,
}

impl Drop for Consumer {
    fn drop(&mut self) {
        self.state.resumable.store(false, Ordering::Release);
        if !self.state.detached.load(Ordering::Acquire) {
            let _ = self.link.writer.as_ref().try_write(b"false\n");
        }
    }
}

async fn reconnect(ticket: &Ticket) -> Result<Link> {
    let mut link = Link::new(UnixStream::connect(&ticket.path).await?);
    send(&mut link.writer, &ticket.nonce).await?;
    Ok(link)
}

pub(super) async fn serve(mut link: Link, launch: Launch) -> Result<()> {
    let watch = super::guard::Watch::start(&mut link).await?;
    let guard = watch.guard.clone();
    tokio::select! {
        biased;
        () = watch.revoked() => anyhow::bail!("Model connection lost network permission"),
        result = request(link, launch, guard) => result,
    }
}

async fn request(mut link: Link, launch: Launch, guard: super::guard::Guard) -> Result<()> {
    let policy = if launch.route.reject_redirects {
        ClientRedirectPolicy::Reject
    } else {
        ClientRedirectPolicy::Default
    };
    let http = create_client_for_route(
        &launch.route.factory(),
        &launch.url,
        ClientRouteClass::Api,
        policy,
    )?;
    let mut request = Request::new(Method::POST, launch.url);
    request.timeout = launch.timeout;
    request.response_body_limit_bytes = launch.limit;
    request.headers = decode(launch.headers)?;
    request.body = launch
        .body
        .map(|b| STANDARD.decode(b).map(|data| RequestBody::Raw(data.into())))
        .transpose()?;
    let transport = ReqwestTransport::from_http_client(http);
    let response = tokio::select! {
        _ = link.reader.next_line() => return Ok(()),
        response = transport.stream(request) => response,
    };
    let response = match response {
        Ok(response) => response,
        Err(TransportError::Http {
            status,
            headers,
            body,
            ..
        }) => {
            return send(
                &mut link.writer,
                &Head::Http(status.as_u16(), encode(&headers.unwrap_or_default()), body),
            )
            .await;
        }
        Err(err) => return send(&mut link.writer, &Head::Failed(err.to_string())).await,
    };
    pump(link, launch.turn, response, Some(guard)).await
}

async fn pump(
    mut link: Link,
    turn: String,
    mut response: StreamResponse,
    guard: Option<super::guard::Guard>,
) -> Result<()> {
    let directory = tempfile::Builder::new()
        .prefix("cr-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let path = directory.path().join("io");
    let listener = UnixListener::bind(&path)?;
    let mut ticket = Ticket {
        path,
        turn,
        nonce: Uuid::new_v4(),
        delivered: 0,
        websocket: false,
        guard,
    };
    let mut prefix = Vec::<u8>::new();
    let mut replay = true;
    let mut pending: Option<Frame> = None;
    loop {
        send(
            &mut link.writer,
            &Head::Ready(
                ticket.clone(),
                response.status.as_u16(),
                encode(&response.headers),
            ),
        )
        .await?;
        let mut rest = std::mem::take(&mut prefix);
        loop {
            let frame = if !rest.is_empty() {
                Frame::Data(STANDARD.encode(std::mem::take(&mut rest)))
            } else if let Some(frame) = pending.take() {
                frame
            } else {
                tokio::select! {
                    result = link.reader.next_line() => {
                        if matches!(result, Ok(Some(_))) {return Ok(())}
                        break;
                    }
                    chunk = response.bytes.next() => match chunk {
                        Some(Ok(data)) if data.is_empty()=>continue,
                        Some(Ok(data)) => Frame::Data(STANDARD.encode(data)),
                        Some(Err(err)) => Frame::Error(err.to_string()),
                        None => Frame::End,
                    }
                }
            };
            if send(&mut link.writer, &frame).await.is_err() {
                pending = Some(frame);
                break;
            }
            match receive::<bool>(&mut link.reader).await {
                Ok(false) => return Ok(()),
                Ok(true) => {
                    let Frame::Data(bytes) = frame else {
                        return Ok(());
                    };
                    if replay {
                        let data = STANDARD.decode(bytes)?;
                        if prefix.len() + data.len() <= MAX_PREFIX {
                            prefix.extend_from_slice(&data);
                        } else {
                            replay = false;
                            prefix.clear();
                        }
                    }
                }
                Err(_) => {
                    pending = Some(frame);
                    break;
                }
            }
        }
        ensure!(replay, "Response exceeds the replay limit");
        link = timeout(super::ATTACH_WINDOW, async {
            loop {
                let (socket, _) = listener.accept().await?;
                let mut next = Link::new(socket);
                if let Ok(Ok(id)) =
                    timeout(Duration::from_secs(3), receive::<Uuid>(&mut next.reader)).await
                    && id == ticket.nonce
                {
                    return anyhow::Ok(next);
                }
            }
        })
        .await
        .context("Response owner disconnected")??;
        ticket.nonce = Uuid::new_v4();
    }
}

#[cfg(test)]
tokio::task_local! {
    pub(crate) static TEST_WORKER: ();
}

fn worker_enabled() -> bool {
    #[cfg(test)]
    if TEST_WORKER.try_with(|_| ()).is_ok() {
        return true;
    }
    super::enabled()
}

fn start_response_worker() -> Result<Link> {
    #[cfg(test)]
    if TEST_WORKER.try_with(|_| ()).is_ok() {
        let (worker, caller) = UnixStream::pair()?;
        tokio::spawn(super::serve(Link::new(worker)));
        return Ok(Link::new(caller));
    }
    spawn_worker(&[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn ag_live_response_survives_two_server_exits() -> Result<()> {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        let response = StreamResponse {
            status: StatusCode::OK,
            headers: HeaderMap::new(),
            bytes: Box::pin(rx),
        };
        let (a, b) = UnixStream::pair()?;
        let worker = tokio::spawn(pump(Link::new(a), "original".into(), response, None));
        let mut link = Link::new(b);
        let mut old = None;
        tx.unbounded_send(Ok(b"response.created".to_vec().into()))
            .unwrap();
        for owner in 1..=3 {
            let Head::Ready(ticket, 200, _) = receive(&mut link.reader).await? else {
                anyhow::bail!("The worker did not restore the original response")
            };
            assert_eq!(ticket.turn, "original");
            assert_ne!(Some(ticket.nonce), old);
            old = Some(ticket.nonce);
            let Frame::Data(data) = receive(&mut link.reader).await? else {
                anyhow::bail!("Missing response prefix")
            };
            assert_eq!(STANDARD.decode(data)?, b"response.created");
            send(&mut link.writer, &true).await?;
            if owner < 3 {
                drop(link);
                link = reconnect(&ticket).await?;
            }
        }
        tx.unbounded_send(Ok(b"final answer".to_vec().into()))
            .unwrap();
        let Frame::Data(data) = receive(&mut link.reader).await? else {
            anyhow::bail!("Missing final response")
        };
        assert_eq!(STANDARD.decode(data)?, b"final answer");
        send(&mut link.writer, &false).await?;
        worker.await??;
        Ok(())
    }
}
