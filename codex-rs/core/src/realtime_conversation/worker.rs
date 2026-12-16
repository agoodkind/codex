//! [ag] Keep the existing-call WebSocket and its transcript decoder in one private process.
//! The current server authenticates each handshake and acknowledges each applied event.

use super::*;
use crate::unified_exec::host;
use crate::unified_exec::host::guard::Guard;
use crate::unified_exec::host::response::{Headers, decode, encode};
use anyhow::{Result, ensure};
use codex_api::{AuthError, AuthHeadersFuture, AuthProvider, SharedAuthProvider};
use codex_http_client::OutboundProxyPolicy;
use codex_protocol::protocol::RealtimeConversationVersion;
use host::{Link, receive, send};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;
use uuid::Uuid;

const WINDOW: Duration = Duration::from_secs(120);

#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Call {
    id: String,
    voice: String,
    endpoint: String,
    account: String,
    user: Option<String>,
    system_proxy: bool,
    sensitive: bool,
    fallback: bool,
}

impl Call {
    fn factory(&self) -> HttpClientFactory {
        let mut factory = HttpClientFactory::new(if self.system_proxy {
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

    fn params(id: &str, voice: &str) -> ConversationStartParams {
        ConversationStartParams {
            client_managed_handoffs: true,
            delegation_ack_filler: None,
            flush_transcript_tail_on_session_end: false,
            codex_responses_as_items: false,
            codex_response_item_prefix: None,
            codex_response_handoff_mode: CodexResponseHandoffMode::Thinking,
            backend_reasoning_status: false,
            codex_response_handoff_channel_prefixes: None,
            model: None,
            output_modality: RealtimeOutputModality::Audio,
            include_startup_context: false,
            initial_items: vec![],
            realtime_start_instructions: None,
            realtime_end_instructions: None,
            prompt: None,
            realtime_session_id: Some(id.to_owned()),
            voice_session_id: Some(voice.to_owned()),
            transport: Some(ConversationStartTransport::ExistingCall {
                call_id: id.to_owned(),
                sideband_base_url: None,
            }),
            version: Some(RealtimeConversationVersion::V3),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Launch {
    call: Call,
    headers: Headers,
    provider: Headers,
    defaults: Headers,
    max_attempts: u64,
    delay: Duration,
    idle: Duration,
}

#[derive(Serialize, Deserialize, Clone)]
struct Ticket {
    call: Call,
    guard: Guard,
    path: PathBuf,
    nonce: Uuid,
    proof: Uuid,
    through: u64,
    generation: u64,
}

#[derive(Serialize, Deserialize)]
enum Input {
    Signed(Option<Headers>),
    Applied(u64),
    Text(String, ConversationTextRole),
    Audio(RealtimeAudioFrame),
    Output(RealtimeOutbound),
    Stop,
}

#[derive(Serialize, Deserialize)]
enum Output {
    Ready(Ticket),
    Authenticate(Headers),
    Accepted,
    Event(u64, RealtimeOutput),
    Closed(Option<String>),
}

type Sign = (Headers, oneshot::Sender<Option<Headers>>);
struct CurrentAuth(mpsc::Sender<Sign>);

impl AuthProvider for CurrentAuth {
    fn add_auth_headers(&self, _: &mut HeaderMap) -> Result<(), AuthError> {
        Err(AuthError::Build(
            "Voice requires the current server to sign the request".into(),
        ))
    }
    fn apply_auth_headers(&self, headers: HeaderMap) -> AuthHeadersFuture<'_> {
        Box::pin(async move {
            let failed =
                || AuthError::Build("The voice owner could not authorize the connection".into());
            let (signed, reply) = oneshot::channel();
            self.0
                .send((encode(&headers), signed))
                .await
                .map_err(|_| failed())?;
            decode(reply.await.map_err(|_| failed())?.ok_or_else(failed)?).map_err(|_| failed())
        })
    }
}

async fn sign(link: &mut Link, auth: &SharedAuthProvider, headers: Headers) -> Result<()> {
    let signed = auth
        .apply_auth_headers(decode(headers)?)
        .await
        .ok()
        .map(|headers| encode(&headers));
    send(&mut link.writer, &Input::Signed(signed)).await
}

async fn reconnect(
    listener: &UnixListener,
    ticket: &mut Ticket,
    pending: &mut Option<RealtimeOutput>,
) -> Result<Link> {
    timeout(WINDOW, async {
        loop {
            let (socket, _) = listener.accept().await?;
            let mut link = Link::new(socket);
            let challenge = async {
                let (nonce, generation, through) =
                    receive::<(Uuid, u64, u64)>(&mut link.reader).await?;
                ensure!(
                    nonce == ticket.nonce && generation == ticket.generation,
                    "Stale voice ticket"
                );
                ensure!(
                    through == ticket.through
                        || (pending.is_some() && ticket.through.checked_add(1) == Some(through)),
                    "Invalid voice receipt"
                );
                let next = Ticket {
                    nonce: Uuid::new_v4(),
                    proof: Uuid::new_v4(),
                    generation: generation
                        .checked_add(1)
                        .context("Voice generation exhausted")?,
                    through,
                    ..ticket.clone()
                };
                send(&mut link.writer, &(ticket.proof, &next)).await?;
                ensure!(
                    receive::<Uuid>(&mut link.reader).await? == next.nonce,
                    "Voice attachment cancelled"
                );
                if through > ticket.through {
                    *pending = None;
                }
                *ticket = next;
                anyhow::Ok(())
            };
            if matches!(timeout(Duration::from_secs(5), challenge).await, Ok(Ok(()))) {
                return Ok(link);
            }
        }
    })
    .await?
}

pub(crate) async fn serve(mut link: Link, launch: Launch, guard: Guard) -> Result<()> {
    let dir = tempfile::Builder::new()
        .prefix("cv-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let path = dir.path().join("io");
    let listener = UnixListener::bind(&path)?;
    let (signer, mut signatures) = mpsc::channel(1);
    let provider = ApiProvider {
        name: "realtime".into(),
        base_url: launch.call.endpoint.clone(),
        query_params: None,
        headers: decode(launch.provider)?,
        retry: codex_api::RetryConfig {
            max_attempts: launch.max_attempts,
            base_delay: launch.delay,
            retry_429: false,
            retry_5xx: false,
            retry_transport: false,
        },
        stream_idle_timeout: launch.idle,
    };
    let parser = RealtimeEventParser::FramelessBidi;
    let config = RealtimeSessionConfig {
        session_id: Some(launch.call.id.clone()),
        instructions: String::new(),
        initial_items: vec![],
        delegation_ack_filler: None,
        model: None,
        event_parser: parser,
        session_mode: RealtimeSessionMode::Conversational,
        output_modality: RealtimeOutputModality::Audio,
    };
    let client = RealtimeWebsocketClient::new(provider, launch.call.factory())
        .with_webrtc_sideband_base_url(launch.call.endpoint.clone())
        .with_auth(Arc::new(CurrentAuth(signer)));
    let headers = decode(launch.headers)?;
    let connection = {
        let start = client.connect_existing_call_sideband(
            config.clone(),
            &launch.call.id,
            headers.clone(),
            decode(launch.defaults)?,
            codex_api::RealtimeTranscriptState::default(),
        );
        tokio::pin!(start);
        loop {
            tokio::select! {
                result=&mut start=> break result?,
                _=link.reader.next_line()=>return Ok(()),
                Some((headers,reply))=signatures.recv()=>{
                    send(&mut link.writer,&Output::Authenticate(headers)).await?;
                    let Input::Signed(signed)=receive(&mut link.reader).await? else {anyhow::bail!("Missing voice authorization")};
                    let _=reply.send(signed);
                }
            }
        }
    };
    let mut ticket = Ticket {
        call: launch.call,
        path,
        guard,
        nonce: Uuid::new_v4(),
        proof: Uuid::new_v4(),
        through: 0,
        generation: 0,
    };
    send(&mut link.writer, &Output::Ready(ticket.clone())).await?;
    let (text, text_rx) = async_channel::bounded(TEXT_IN_QUEUE_CAPACITY);
    let (audio, audio_rx) = async_channel::bounded(AUDIO_IN_QUEUE_CAPACITY);
    let (out, handoff_output_rx) = async_channel::bounded(HANDOFF_OUT_QUEUE_CAPACITY);
    let (events_tx, events) = async_channel::bounded(OUTPUT_EVENTS_QUEUE_CAPACITY);
    let (tail_tx, tail) = async_channel::bounded(1);
    let stop = CancellationToken::new();
    let task = spawn_webrtc_sideband_input_task(RealtimeWebrtcSidebandInputTask {
        client,
        session_config: config,
        call_id: ticket.call.id.clone(),
        sideband_headers: headers,
        session_initialization: RealtimeSidebandSessionInitialization::ExistingCall {
            initial_connection: Some(connection),
        },
        input_channels: RealtimeInputChannels {
            text_rx,
            audio_rx,
            handoff_output_rx,
        },
        events_tx,
        handoff_state: RealtimeHandoffState {
            output_tx: out.clone(),
            last_output: Default::default(),
            stream: Default::default(),
            client_managed_handoffs: true,
            codex_responses_as_items: false,
            codex_response_item_prefix: None,
            codex_response_handoff_mode: CodexResponseHandoffMode::Thinking,
            backend_reasoning_status: false,
            codex_response_handoff_channel_prefixes: Default::default(),
            session_kind: RealtimeSessionKind::V1,
            event_parser: parser,
        },
        session_kind: RealtimeSessionKind::V1,
        event_parser: parser,
        realtime_active: Arc::new(AtomicBool::new(true)),
        transcript_tail_flush: RealtimeTranscriptTailFlush {
            enabled: true,
            event_parser: parser,
            tx: tail_tx,
        },
        stop_token: stop.clone(),
    });
    let mut pending: Option<RealtimeOutput> = None;
    let mut sent = false;
    let mut sign_pending: Option<Sign> = None;
    let mut sign_sent = false;
    loop {
        let result = async {
            if !sent && let Some(event) = &pending {
                send(&mut link.writer, &Output::Event(ticket.through + 1, event.clone())).await?;
                sent = true;
            }
            if !sign_sent && let Some((headers, _)) = &sign_pending {
                send(&mut link.writer, &Output::Authenticate(headers.clone())).await?;
                sign_sent = true;
            }
            let input = tokio::select! {
                input = receive::<Input>(&mut link.reader) => input?,
                auth = signatures.recv(), if sign_pending.is_none() && !signatures.is_closed() => {
                    sign_pending = auth;
                    return anyhow::Ok(false);
                }
                event = events.recv(), if pending.is_none() => {
                    match event {
                        Ok(event) => pending = Some(event),
                        Err(_) => {
                            let _ = send(&mut link.writer, &Output::Closed(tail.recv().await.ok())).await;
                            return Ok(true);
                        }
                    }
                    return Ok(false);
                }
            };
            match input {
                Input::Signed(headers) => {
                    let (_, signer) = sign_pending.take().context("Unexpected voice authorization")?;
                    let _ = signer.send(headers);
                    sign_sent = false;
                    return Ok(false);
                }
                Input::Applied(n) => {
                    ensure!(sent && n == ticket.through + 1, "Unexpected voice receipt");
                    ticket.through = n;
                    pending = None;
                    sent = false;
                    return Ok(false);
                }
                Input::Text(data, role) => text.send(ConversationTextParams { text: data, role }).await?,
                Input::Audio(frame) => audio.send(frame).await?,
                Input::Output(output) => out.send(output).await?,
                Input::Stop => {
                    stop.cancel();
                    return Ok(false);
                }
            }
            send(&mut link.writer, &Output::Accepted).await?;
            Ok(false)
        }.await;
        match result {
            Ok(false) => {}
            Ok(true) => {
                task.await?;
                return Ok(());
            }
            Err(_) if stop.is_cancelled() => return Ok(()),
            Err(_) => {
                drop(link);
                link = reconnect(&listener, &mut ticket, &mut pending).await?;
                sent = false;
                sign_sent = false;
            }
        }
    }
}

struct Activation {
    voice: String,
    restore: Option<Ticket>,
    control: std::sync::OnceLock<Arc<Control>>,
}

tokio::task_local! {
    static ACTIVE: Activation;
}

pub(super) fn current() -> Option<Arc<Control>> {
    ACTIVE
        .try_with(|operation| operation.control.get().cloned())
        .ok()
        .flatten()
}

pub(super) fn restoring() -> bool {
    ACTIVE
        .try_with(|operation| operation.restore.is_some())
        .unwrap_or(false)
}

pub(super) async fn initial<T>(voice: String, start: impl Future<Output = T>) -> T {
    ACTIVE
        .scope(
            Activation {
                voice,
                restore: None,
                control: Default::default(),
            },
            start,
        )
        .await
}

pub(super) fn eligible(params: &ConversationStartParams) -> Option<String> {
    if !host::enabled() {
        return None;
    }
    let id = params.realtime_session_id.as_deref()?;
    let voice = params.voice_session_id.as_deref()?;
    (Call::params(id, voice) == *params).then(|| voice.to_owned())
}

pub(crate) struct Control {
    requests: mpsc::Sender<oneshot::Sender<(Ticket, oneshot::Sender<()>)>>,
    pub(super) applied: Notify,
    pub(crate) paused: AtomicBool,
    pub(crate) transferred: AtomicBool,
}

pub(super) struct Owner {
    pub(super) channels: RealtimeInputChannels,
    pub(super) events: Sender<RealtimeOutput>,
    pub(super) tail: Sender<String>,
    pub(super) stop: CancellationToken,
}

async fn drive(
    mut link: Link,
    mut ticket: Ticket,
    mut requests: mpsc::Receiver<oneshot::Sender<(Ticket, oneshot::Sender<()>)>>,
    control: &Control,
    owner: &Owner,
    auth: SharedAuthProvider,
) -> Result<()> {
    let mut pending = false;
    let mut writing = false;
    let mut stopping = false;
    loop {
        let command = tokio::select! {
            biased;
            () = owner.stop.cancelled(), if !stopping => {
                stopping = true;
                Input::Stop
            }
            () = control.applied.notified(), if pending => {
                ticket.through += 1;
                pending = false;
                send(&mut link.writer, &Input::Applied(ticket.through)).await?;
                continue;
            }
            Ok(text) = owner.channels.text_rx.recv(), if !writing && !stopping => Input::Text(text.text, text.role),
            Ok(output) = owner.channels.handoff_output_rx.recv(), if !writing && !stopping => Input::Output(output),
            Ok(audio) = owner.channels.audio_rx.recv(), if !writing && !stopping => Input::Audio(audio),
            Some(request) = requests.recv(), if !pending && !writing && !stopping => {
                let (release, wait) = oneshot::channel();
                if request.send((ticket.clone(), release)).is_ok() {
                    tokio::select! {
                        _ = wait => {},
                        _ = owner.stop.cancelled() => {},
                    }
                    if control.transferred.load(Ordering::Acquire) { return Ok(()) }
                }
                continue;
            }
            reply = receive::<Output>(&mut link.reader) => {
                match reply? {
                    Output::Event(sequence, event) => {
                        ensure!(!pending && sequence == ticket.through + 1, "Unexpected voice event");
                        if owner.events.send(event).await.is_err() {
                            send(&mut link.writer, &Input::Stop).await?;
                            return Ok(());
                        }
                        pending = true;
                    }
                    Output::Accepted if writing => writing = false,
                    Output::Authenticate(headers) => sign(&mut link, &auth, headers).await?,
                    Output::Closed(tail) => {
                        if let Some(tail) = tail { let _ = owner.tail.send(tail).await; }
                        return Ok(());
                    }
                    _ => anyhow::bail!("Unexpected voice reply"),
                }
                continue;
            }
        };
        if !matches!(command, Input::Stop) {
            writing = true;
        }
        send(&mut link.writer, &command).await?;
    }
}

async fn attach(ticket: &Ticket) -> Result<(Link, Ticket)> {
    let mut link = Link::new(UnixStream::connect(&ticket.path).await?);
    send(
        &mut link.writer,
        &(ticket.nonce, ticket.generation, ticket.through),
    )
    .await?;
    let (proof, next) = receive::<(Uuid, Ticket)>(&mut link.reader).await?;
    ensure!(
        proof == ticket.proof
            && next.call == ticket.call
            && next.generation == ticket.generation + 1
            && next.through == ticket.through,
        "Voice owner mismatch"
    );
    send(&mut link.writer, &next.nonce).await?;
    Ok((link, next))
}

async fn ready(mut link: Link, auth: &SharedAuthProvider) -> Result<(Link, Ticket)> {
    loop {
        match receive::<Output>(&mut link.reader).await? {
            Output::Ready(ticket) => return Ok((link, ticket)),
            Output::Authenticate(headers) => sign(&mut link, auth, headers).await?,
            _ => anyhow::bail!("Voice did not confirm startup"),
        }
    }
}

pub(super) struct Setup {
    call: Call,
    permit: codex_http_client::NetworkPermit,
}

pub(super) fn setup(
    factory: &HttpClientFactory,
    call_id: &str,
    endpoint: &str,
    auth_manager: &codex_login::AuthManager,
    config: &RealtimeSessionConfig,
) -> Option<Setup> {
    let voice = ACTIVE.try_with(|operation| operation.voice.clone()).ok()?;
    if config.event_parser != RealtimeEventParser::FramelessBidi
        || config.session_mode != RealtimeSessionMode::Conversational
        || config.session_id.as_deref() != Some(call_id)
    {
        return None;
    }
    let auth = auth_manager.auth_cached()?;
    let call = Call {
        id: call_id.into(),
        voice,
        endpoint: endpoint.into(),
        account: auth.get_account_id()?,
        user: auth.get_chatgpt_user_id(),
        system_proxy: factory.outbound_proxy_policy() == OutboundProxyPolicy::RespectSystemProxy,
        sensitive: factory.protects_sensitive_headers(),
        fallback: factory.allows_system_proxy_fallback(),
    };
    if call
        .factory()
        .with_network_policy(factory.network_policy().clone())
        != *factory
    {
        return None;
    }
    let permit = factory
        .network_policy()
        .acquire_for_unsupported_sdk()
        .ok()?;
    Some(Setup { call, permit })
}

pub(super) async fn start(
    setup: Setup,
    provider: ApiProvider,
    headers: HeaderMap,
    auth: SharedAuthProvider,
    owner: Owner,
) -> Result<JoinHandle<()>> {
    let (link, ticket) = if let Some(saved) = ACTIVE.with(|active| active.restore.clone()) {
        ensure!(
            saved.call == setup.call,
            "Voice account or endpoint changed"
        );
        saved.guard.register(setup.permit).await?;
        timeout(Duration::from_secs(10), attach(&saved)).await??
    } else {
        let launch = Launch {
            call: setup.call,
            headers: encode(&headers),
            provider: encode(&provider.headers),
            defaults: encode(&default_headers()),
            max_attempts: provider.retry.max_attempts,
            delay: provider.retry.base_delay,
            idle: provider.stream_idle_timeout,
        };
        let link = host::start_voice(launch, setup.permit).await?;
        ready(link, &auth).await?
    };
    let (requests, rx) = mpsc::channel(1);
    let control = Arc::new(Control {
        requests,
        applied: Notify::new(),
        paused: AtomicBool::new(false),
        transferred: AtomicBool::new(false),
    });
    ensure!(
        ACTIVE.with(|active| active.control.set(Arc::clone(&control)).is_ok()),
        "Repeated voice attachment"
    );
    Ok(tokio::spawn(async move {
        if drive(link, ticket, rx, &control, &owner, auth)
            .await
            .is_err()
        {
            let _ = owner
                .events
                .send((
                    RealtimeEvent::Error("Voice worker disconnected".into()),
                    vec![],
                ))
                .await;
        }
        if !control.transferred.load(Ordering::Acquire) {
            owner.stop.cancel();
        }
    }))
}

#[derive(Serialize, Deserialize)]
struct Snapshot<H = crate::realtime_history::RealtimeHistoryState> {
    thread: codex_protocol::ThreadId,
    sub_id: String,
    ticket: Ticket,
    history: H,
}

struct Reservation {
    control: Arc<Control>,
    _release: oneshot::Sender<()>,
    _lifecycle: tokio::sync::OwnedRwLockWriteGuard<()>,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.control.paused.store(false, Ordering::Release);
    }
}

impl crate::CodexThread {
    pub async fn reserve_voice_for_update(
        &self,
    ) -> Result<Option<(Vec<u8>, Arc<dyn Send + Sync>)>> {
        let state = self.session.conversation.state.lock().await;
        let Some(current) = state.conversation.as_ref() else {
            return Ok(None);
        };
        let Some(control) = current.worker.clone() else {
            return Ok(None);
        };
        ensure!(
            !state.closing && !state.ending && !current.stop_token.is_cancelled(),
            "Voice is closing"
        );
        // Hold queued calls, speech and stop requests until commit or rollback.
        let lifecycle = Arc::clone(&self.session.conversation.lifecycle)
            .try_write_owned()
            .context("Voice still has queued commands")?;
        let sub_id = current.sub_id.clone();
        drop(state);
        let (sender, reply) = oneshot::channel();
        control
            .requests
            .try_send(sender)
            .map_err(|_| anyhow::anyhow!("Voice is busy"))?;
        let (ticket, release) = timeout(Duration::from_secs(2), reply).await??;
        let history = self
            .session
            .realtime_history
            .as_ref()
            .context("Missing voice timeline")?
            .lock()
            .await;
        ensure!(
            history.transferable(&ticket.call.id),
            "Voice still has pending work"
        );
        let snapshot = serde_json::to_vec(&Snapshot {
            thread: self.session.thread_id(),
            sub_id,
            ticket,
            history: &*history,
        })?;
        ensure!(
            snapshot.len() < 4 * 1024 * 1024,
            "Voice checkpoint exceeds transfer size"
        );
        control.paused.store(true, Ordering::Release);
        Ok(Some((
            snapshot,
            Arc::new(Reservation {
                control,
                _release: release,
                _lifecycle: lifecycle,
            }),
        )))
    }

    pub async fn register_voice_for_update(&self, bytes: &[u8]) -> Result<()> {
        let saved: Snapshot = serde_json::from_slice(bytes)?;
        ensure!(
            saved.thread == self.session.thread_id()
                && saved.history.transferable(&saved.ticket.call.id),
            "Voice belongs to another thread"
        );
        let auth = self
            .session
            .services
            .model_client
            .auth_manager()
            .unwrap_or_else(|| Arc::clone(&self.session.services.auth_manager));
        let current = auth
            .auth_cached()
            .context("Voice requires the original account")?;
        ensure!(
            current.get_account_id().as_ref() == Some(&saved.ticket.call.account)
                && current.get_chatgpt_user_id() == saved.ticket.call.user,
            "Voice account changed"
        );
        let config = self.config().await;
        saved
            .ticket
            .guard
            .register(
                config
                    .application_network_policy
                    .acquire_for_unsupported_sdk()?,
            )
            .await?;
        Ok(())
    }

    pub async fn resume_voice_for_update(&self, bytes: &[u8]) -> Result<()> {
        let saved: Snapshot = serde_json::from_slice(bytes)?;
        ensure!(
            saved.thread == self.session.thread_id()
                && saved.history.transferable(&saved.ticket.call.id),
            "Voice belongs to another thread"
        );
        let params = Call::params(&saved.ticket.call.id, &saved.ticket.call.voice);
        let prepared = prepare_realtime_start(&self.session, params).await?;
        let frames = self.session.initialize_realtime_history().await?;
        ensure!(
            frames == saved.history.frames_enabled(),
            "Voice history mode changed"
        );
        let history = self
            .session
            .realtime_history
            .as_ref()
            .context("Missing voice history")?;
        *history.lock().await = saved.history;
        let activation = Activation {
            voice: saved.ticket.call.voice.clone(),
            restore: Some(saved.ticket),
            control: Default::default(),
        };
        ACTIVE
            .scope(
                activation,
                handle_start_inner(&self.session, &saved.sub_id, prepared),
            )
            .await?;
        Ok(())
    }
}

#[cfg(test)]
#[tokio::test]
async fn ag_live_voice_replays_only_unacknowledged_output() -> Result<()> {
    use futures::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    struct TestAuth;
    impl AuthProvider for TestAuth {
        fn add_auth_headers(&self, _: &mut HeaderMap) -> Result<(), AuthError> {
            Ok(())
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let launch = Launch {
        call: Call {
            id: "rtc_voice_test".into(),
            voice: Uuid::new_v4().to_string(),
            endpoint: format!("ws://{}", listener.local_addr()?),
            account: "fixture".into(),
            user: None,
            system_proxy: false,
            sensitive: false,
            fallback: false,
        },
        headers: vec![],
        provider: vec![],
        defaults: vec![],
        max_attempts: 0,
        delay: Duration::ZERO,
        idle: Duration::from_secs(30),
    };
    let (worker, client) = UnixStream::pair()?;
    let task = tokio::spawn(host::serve_voice(Link::new(worker), launch));
    let mut link = Link::new(client);
    host::guard::authorize(
        &mut link,
        codex_http_client::NetworkPolicy::unmanaged().acquire_for_unsupported_sdk()?,
    )
    .await?;
    let auth: SharedAuthProvider = Arc::new(TestAuth);
    let accept = async {
        let (socket, _) = listener.accept().await?;
        anyhow::Ok(tokio_tungstenite::accept_async(socket).await?)
    };
    let ((mut link, mut ticket), mut peer) = tokio::try_join!(ready(link, &auth), accept)?;
    let original = ticket.clone();
    let fragment = json!({"type":"input_transcript.added","item":{"text":"pending"}});
    peer.send(Message::Text(fragment.to_string().into()))
        .await?;
    for owner in 0..=2 {
        assert_eq!(ticket.generation, owner);
        let Output::Event(sequence, (RealtimeEvent::InputTranscriptDelta(delta), _)) =
            receive(&mut link.reader).await?
        else {
            anyhow::bail!("Missing partial caption");
        };
        assert_eq!(sequence, 1);
        assert_eq!(delta.delta, "pending");
        if owner == 2 {
            send(&mut link.writer, &Input::Applied(sequence)).await?;
            break;
        }
        drop(link);
        if owner == 1 {
            assert!(attach(&original).await.is_err());
        }
        (link, ticket) = attach(&ticket).await?;
    }
    let done = json!({"type":"turn.done","turn":{"role":"user","transcript":"pending caption"}});
    peer.send(Message::Text(done.to_string().into())).await?;
    let Output::Event(2, (RealtimeEvent::InputTranscriptDone(done), _)) =
        receive(&mut link.reader).await?
    else {
        anyhow::bail!("Missing final caption");
    };
    assert_eq!(done.text, "pending caption");
    send(&mut link.writer, &Input::Applied(2)).await?;
    send(&mut link.writer, &Input::Stop).await?;
    assert!(matches!(peer.next().await, Some(Ok(Message::Close(_)))));
    task.await??;
    Ok(())
}
