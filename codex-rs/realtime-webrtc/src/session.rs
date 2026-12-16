//! Synchronous UI handles for one helper-owning actor. Closing any handle or dropping the last
//! owner cancels pending I/O; bounded, ordered commands preserve every mute transition.
//! A shared process-lifetime runtime keeps child reapers alive after an actor stops.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicU16;
use std::sync::atomic::Ordering;
use std::sync::mpsc as blocking;
use std::time::Duration;

use anyhow::Result;
use futures::future::AbortHandle;
use futures::future::AbortRegistration;
use futures::future::Abortable;
use tokio::sync::mpsc;

use crate::AudioControls;
use crate::AudioDeviceSelection;
use crate::ConnectionError;
use crate::SessionDescription;
use crate::VoiceCall;
use crate::VoiceHost;

// Handshake (30s), runtime initialization (30s), call and media claims (10s), offer gathering (20s), plus overhead.
const STARTUP_WAIT: Duration = Duration::from_secs(/*secs*/ 95);
// An in-flight request (5s), answer (20s), devices (5s), controls (5s), plus overhead.
const ANSWER_WAIT: Duration = Duration::from_secs(/*secs*/ 40);
static RUNTIME: Mutex<Option<Arc<tokio::runtime::Runtime>>> = Mutex::new(None);

enum Command {
    Answer(
        SessionDescription,
        blocking::SyncSender<std::result::Result<(), crate::ConnectionError>>,
    ),
    Controls(AudioControls),
    #[cfg(unix)]
    Detach(MediaTicket, tokio::sync::oneshot::Sender<()>),
}

#[derive(Default)]
struct State {
    microphone: AtomicU16,
    speaker: AtomicU16,
    error: Mutex<Option<(ConnectionError, String)>>,
}

struct Owner {
    #[cfg(unix)]
    media: Option<(std::path::PathBuf, u64)>,
    sender: mpsc::Sender<Command>,
    stop: AbortHandle,
    state: Arc<State>,
    controls: Arc<Mutex<AudioControls>>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.stop.abort();
    }
}

/// A cloned handle shares ownership; native media remains entirely inside the child process.
#[derive(Clone)]
pub struct RealtimeWebrtcSessionHandle(Arc<Owner>);

impl std::fmt::Debug for RealtimeWebrtcSessionHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RealtimeWebrtcSessionHandle")
    }
}

/// An offer is not proof of connectivity or working devices.
pub struct StartedRealtimeWebrtcSession {
    pub offer_sdp: String,
    pub handle: RealtimeWebrtcSessionHandle,
}

impl std::fmt::Debug for StartedRealtimeWebrtcSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StartedRealtimeWebrtcSession { offer_sdp: [REDACTED] }")
    }
}

pub struct RealtimeWebrtcSession;

impl RealtimeWebrtcSession {
    /// Check package availability without loading native code or touching any audio device.
    /// Linux packages may pair a musl application with a GNU helper; startup checks host loading.
    pub fn is_supported() -> bool {
        cfg!(any(
            target_os = "macos",
            target_os = "linux",
            all(windows, target_env = "msvc")
        )) && codex_install_context::InstallContext::current()
            .package_layout
            .as_ref()
            .is_some_and(|package| package_has_runtime(package.package_dir.as_path()))
    }

    /// Called off the UI thread. Cancellation also owns startup before a handle is returned.
    pub fn start(
        abort: AbortRegistration,
        selection: AudioDeviceSelection,
        call: VoiceCall,
    ) -> Result<StartedRealtimeWebrtcSession> {
        let package = codex_install_context::InstallContext::current()
            .package_layout
            .clone()
            .ok_or_else(|| anyhow::anyhow!("voice package unavailable"))?;
        let build_commit = codex_build_info::BuildInfo::get().build_commit().to_owned();
        let (sender, receiver) = mpsc::channel(/*buffer*/ 8);
        let (offer, result) = blocking::sync_channel(/*bound*/ 1);
        let (stop, stopped) = AbortHandle::new_pair();
        let state = Arc::new(State::default());
        let controls = Arc::new(Mutex::new(AudioControls {
            microphone_muted: false,
            speaker_suppressed: false,
        }));
        let handle = RealtimeWebrtcSessionHandle(Arc::new(Owner {
            #[cfg(unix)]
            media: None,
            sender,
            stop,
            state: state.clone(),
            controls: controls.clone(),
        }));
        let runtime = {
            let mut runtime = RUNTIME
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(runtime) = runtime.as_ref() {
                runtime.clone()
            } else {
                let shared = Arc::new(
                    tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(/*val*/ 1)
                        .enable_all()
                        .build()?,
                );
                *runtime = Some(shared.clone());
                shared
            }
        };
        std::thread::Builder::new()
            .name("voice-session".into())
            .spawn(move || {
                let mut receiver = receiver;
                let task = async {
                    report_failure(ConnectionError::Transport, call.claim().await)?;
                    let host = report_failure(
                        ConnectionError::HelperStartup,
                        VoiceHost::connect(&package, &build_commit).await,
                    )?;
                    let host = report_failure(
                        ConnectionError::RuntimeInitialization,
                        host.initialize_runtime().await,
                    )?;
                    let (host, sdp) = report_failure(
                        ConnectionError::Transport,
                        host.start_transport(call.media_path.clone()).await,
                    )?;
                    offer
                        .send(Ok(sdp.into_sdp()))
                        .map_err(|_| anyhow::anyhow!("voice startup cancelled"))?;
                    run(host, &mut receiver, &state, &controls, selection).await
                };
                let result = runtime.block_on(Abortable::new(Abortable::new(task, abort), stopped));
                if let Ok(Ok(Err(error))) = result {
                    let failure = error
                        .downcast_ref::<ConnectionError>()
                        .copied()
                        .unwrap_or(ConnectionError::Failed);
                    let _ = offer.try_send(Err(failure));
                    *state
                        .error
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) =
                        Some((failure, failure.to_string()));
                }
            })?;
        let offer_sdp = result
            .recv_timeout(STARTUP_WAIT)
            .map_err(|_| anyhow::anyhow!("voice startup failed"))??;
        Ok(StartedRealtimeWebrtcSession { offer_sdp, handle })
    }
}

// Availability is not proof of runtime integrity, device access, or session connectivity.
fn package_has_runtime(package: &std::path::Path) -> bool {
    let voice = package.join("codex-resources/voice");
    let (helper, runtime) = if cfg!(target_os = "macos") {
        ("bin/codex-voice-host", "lib/libgstreamer-1.0.0.dylib")
    } else if cfg!(windows) {
        ("bin/codex-voice-host.exe", "bin/gstreamer-1.0-0.dll")
    } else {
        ("bin/codex-voice-host", "lib/libgstreamer-1.0.so.0")
    };
    voice.join(helper).is_file() && voice.join(runtime).is_file()
}

impl RealtimeWebrtcSessionHandle {
    pub fn close(&self) {
        self.0.stop.abort();
    }

    /// Queue an ordered privacy transition; saturation terminates the session instead of dropping it.
    pub fn set_microphone_muted(&self, muted: bool) -> Result<()> {
        let mut controls = self
            .0
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        controls.microphone_muted = muted;
        self.send(Command::Controls(*controls))
    }

    pub fn set_speaker_suppressed(&self, suppressed: bool) {
        let mut controls = self
            .0
            .controls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        controls.speaker_suppressed = suppressed;
        let _ = self.send(Command::Controls(*controls));
    }

    /// Called off the UI thread; return only after negotiation, device startup and restored controls.
    pub fn apply_answer_sdp(
        &self,
        answer: String,
    ) -> std::result::Result<(), crate::ConnectionError> {
        let sdp =
            SessionDescription::try_from(answer).map_err(|_| crate::ConnectionError::Failed)?;
        let (complete, result) = blocking::sync_channel(/*bound*/ 1);
        self.send(Command::Answer(sdp, complete))
            .map_err(|_| crate::ConnectionError::Failed)?;
        match result.recv_timeout(ANSWER_WAIT) {
            Ok(result) => result,
            Err(_) => {
                self.close();
                Err(crate::ConnectionError::Failed)
            }
        }
    }

    pub fn take_error(&self) -> Option<(ConnectionError, String)> {
        self.0
            .state
            .error
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    pub fn take_microphone_peak(&self) -> u16 {
        self.0.state.microphone.swap(/*val*/ 0, Ordering::AcqRel)
    }

    pub fn take_speaker_peak(&self) -> u16 {
        self.0.state.speaker.swap(/*val*/ 0, Ordering::AcqRel)
    }

    fn send(&self, command: Command) -> Result<()> {
        if self.0.sender.try_send(command).is_err() {
            let mut error = self
                .0
                .state
                .error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if error.is_none() {
                *error = Some((
                    ConnectionError::Failed,
                    "Voice control channel unavailable.".into(),
                ));
            }
            self.close();
            anyhow::bail!("voice control channel unavailable");
        }
        Ok(())
    }
}

async fn run(
    mut host: VoiceHost,
    commands: &mut mpsc::Receiver<Command>,
    state: &State,
    controls: &Mutex<AudioControls>,
    selection: AudioDeviceSelection,
) -> Result<()> {
    let mut connected = false;
    let mut poll = tokio::time::interval(Duration::from_millis(/*millis*/ 50));
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            command = commands.recv() => match command {
                Some(Command::Answer(sdp, complete)) if !connected => {
                    let startup = async {
                        let mut host = report_failure(ConnectionError::Transport, host.apply_answer(sdp).await)?;
                        host = report_failure(ConnectionError::AudioDevices, host.open_devices(selection.clone()).await)?;
                        let applied = startup_controls(commands, controls, |initial| {
                            host.begin_audio_controls(initial)
                        });
                        let applied = report_failure(ConnectionError::AudioControls, applied)?;
                        report_failure(ConnectionError::AudioControls, applied.await)?;
                        Ok::<_, anyhow::Error>(host)
                    }.await;
                    host = match startup {
                        Ok(host) => host,
                        Err(error) => {
                            let failure = error.downcast_ref::<ConnectionError>()
                                .copied().unwrap_or(ConnectionError::Failed);
                            let _ = complete.send(Err(failure));
                            // This failure is delivered by the startup completion only.
                            return std::future::pending().await;
                        }
                    };
                    connected = true;
                    let _ = complete.send(Ok(()));
                }
                Some(Command::Controls(next)) => {
                    if connected {
                        report_failure(ConnectionError::AudioControls, host.set_audio_controls(next).await)?;
                    }
                }
                Some(_) => anyhow::bail!("invalid voice command"),
                None => return report_failure(ConnectionError::Shutdown, host.close().await),
            },
            _ = poll.tick() => {
                let audio = report_failure(ConnectionError::AudioSession, host.inspect_audio().await)?;
                state.microphone.fetch_max(audio.microphone_peak, Ordering::Release);
                state.speaker.fetch_max(audio.speaker_peak, Ordering::Release);
            }
        }
    }
}

// Keep diagnostics bounded and independent of untyped native, SDP, or device error text.
fn report_failure<T>(stage: ConnectionError, result: Result<T>) -> Result<T> {
    result.map_err(|error| {
        let kind = if error.is::<tokio::time::error::Elapsed>() {
            "timeout"
        } else if let Some(error) = error.downcast_ref::<std::io::Error>() {
            match error.kind() {
                std::io::ErrorKind::UnexpectedEof
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::ConnectionReset => "closed",
                std::io::ErrorKind::InvalidData => "protocol",
                _ => "io",
            }
        } else {
            "other"
        };
        tracing::warn!(?stage, kind, "voice session operation failed");
        let failure = error
            .downcast_ref::<ConnectionError>()
            .copied()
            .unwrap_or(stage);
        // Replace the original error instead of retaining a potentially sensitive source chain.
        anyhow::Error::new(failure)
    })
}

// Devices are still disabled. The snapshot and request enqueue share the setters' lock;
// later setters remain ordered after this request without waiting for its acknowledgement.
fn startup_controls<T>(
    commands: &mut mpsc::Receiver<Command>,
    controls: &Mutex<AudioControls>,
    dispatch: impl FnOnce(AudioControls) -> Result<T>,
) -> Result<T> {
    let controls = controls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for _ in 0..commands.max_capacity() {
        match commands.try_recv() {
            Ok(Command::Controls(_)) => {}
            Err(mpsc::error::TryRecvError::Empty) => return dispatch(*controls),
            Ok(_) | Err(mpsc::error::TryRecvError::Disconnected) => {
                anyhow::bail!("voice startup control sequence invalid");
            }
        }
    }
    anyhow::ensure!(commands.is_empty(), "voice startup controls overloaded");
    dispatch(*controls)
}

// [ag] The private media process keeps the original actor, device handles and lock observers.
#[cfg(unix)]
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct MediaTicket {
    path: std::path::PathBuf,
    generation: u64,
    client: [u8; 16],
    worker: [u8; 16],
    controls: AudioControls,
}

#[cfg(unix)]
#[derive(serde::Serialize, serde::Deserialize)]
enum Request {
    Start(AudioDeviceSelection, std::path::PathBuf),
    Answer(SessionDescription),
    Controls(AudioControls),
    Inspect,
    Detach(MediaTicket),
}

#[cfg(unix)]
#[derive(serde::Serialize, serde::Deserialize)]
enum Reply {
    Offer(String, std::path::PathBuf),
    State(
        crate::AudioState,
        Option<std::result::Result<(), ConnectionError>>,
    ),
    Error(ConnectionError),
    Detached,
}

#[cfg(unix)]
async fn receive<T: serde::de::DeserializeOwned>(stream: &mut tokio::net::UnixStream) -> Result<T> {
    use tokio::io::AsyncReadExt;
    let size = stream.read_u32().await? as usize;
    anyhow::ensure!(size <= crate::MAX_FRAME_BYTES, "Invalid media request size");
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("Invalid media request"))
}

#[cfg(unix)]
async fn transmit(
    stream: &mut tokio::net::UnixStream,
    message: &impl serde::Serialize,
) -> Result<()> {
    use tokio::io::AsyncWriteExt;
    let bytes = serde_json::to_vec(message)?;
    anyhow::ensure!(
        bytes.len() <= crate::MAX_FRAME_BYTES,
        "Invalid media request size"
    );
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    Ok(())
}

#[cfg(unix)]
impl RealtimeWebrtcSession {
    pub async fn serve_media(
        mut stream: tokio::net::UnixStream,
        listener: tokio::net::UnixListener,
        lock: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        let Request::Start(selection, path) = receive(&mut stream).await? else {
            anyhow::bail!("Expected a voice startup request");
        };
        let call = VoiceCall::new(path);
        let takeover = call.clone().takeover_requested();
        let (abort, registration) = AbortHandle::new_pair();
        let serve = async {
            let startup =
                tokio::task::spawn_blocking(move || Self::start(registration, selection, call));
            // A cancelled offer closes the controller before the actor finishes startup.
            use tokio::io::AsyncReadExt;
            let result = tokio::select! {
                result = startup => result?,
                _ = stream.read_u8() => anyhow::bail!("Voice startup cancelled"),
            };
            let started = match result {
                Ok(started) => started,
                Err(error) => {
                    let stage = error
                        .downcast_ref::<ConnectionError>()
                        .copied()
                        .unwrap_or(ConnectionError::Failed);
                    return transmit(&mut stream, &Reply::Error(stage)).await;
                }
            };
            let path = listener
                .local_addr()?
                .as_pathname()
                .ok_or_else(|| anyhow::anyhow!("Missing media socket"))?
                .to_owned();
            transmit(&mut stream, &Reply::Offer(started.offer_sdp, path)).await?;
            started.handle.serve_controls(stream, listener).await
        };
        let result = tokio::select! {
            biased;
            result = lock => result,
            result = takeover => result.map_err(Into::into),
            result = serve => result,
        };
        abort.abort();
        result
    }

    pub fn start_media(
        socket: std::os::unix::net::UnixStream,
        abort: AbortRegistration,
        selection: AudioDeviceSelection,
        call: VoiceCall,
    ) -> Result<StartedRealtimeWebrtcSession> {
        let (offer, response) = blocking::sync_channel(1);
        socket.set_nonblocking(true)?;
        std::thread::Builder::new()
            .name("voice-controller".into())
            .spawn(move || {
                let session = async {
                    let mut stream = tokio::net::UnixStream::from_std(socket)?;
                    transmit(&mut stream, &Request::Start(selection, call.media_path)).await?;
                    let (sdp, path) = match receive(&mut stream).await? {
                        Reply::Offer(sdp, path) => (sdp, path),
                        Reply::Error(error) => return Err(error.into()),
                        _ => anyhow::bail!("Invalid voice startup reply"),
                    };
                    let controls = AudioControls {
                        microphone_muted: false,
                        speaker_suppressed: false,
                    };
                    let (handle, controller) = Controller::new(path, 0, controls);
                    offer
                        .send(Ok(StartedRealtimeWebrtcSession {
                            offer_sdp: sdp,
                            handle,
                        }))
                        .map_err(|_| anyhow::anyhow!("Voice startup cancelled"))?;
                    controller.run(stream).await;
                    Ok::<_, anyhow::Error>(())
                };
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(anyhow::Error::from)
                    .and_then(|rt| {
                        rt.block_on(Abortable::new(session, abort))
                            .map_err(anyhow::Error::from)?
                    });
                if let Err(error) = result {
                    let _ = offer.try_send(Err(error));
                }
            })?;
        response.recv_timeout(STARTUP_WAIT)?
    }
}

#[cfg(unix)]
struct Controller {
    commands: mpsc::Receiver<Command>,
    state: Arc<State>,
    stopped: AbortRegistration,
}

#[cfg(unix)]
impl Controller {
    fn new(
        path: std::path::PathBuf,
        generation: u64,
        controls: AudioControls,
    ) -> (RealtimeWebrtcSessionHandle, Self) {
        let (sender, commands) = mpsc::channel(8);
        let (stop, stopped) = AbortHandle::new_pair();
        let state = Arc::new(State::default());
        let handle = RealtimeWebrtcSessionHandle(Arc::new(Owner {
            sender,
            stop,
            state: state.clone(),
            controls: Arc::new(Mutex::new(controls)),
            media: Some((path, generation)),
        }));
        (
            handle,
            Self {
                commands,
                state,
                stopped,
            },
        )
    }

    async fn run(self, mut stream: tokio::net::UnixStream) {
        let Self {
            mut commands,
            state,
            stopped,
        } = self;
        let task = async {
            let mut answer: Option<blocking::SyncSender<std::result::Result<(), ConnectionError>>> =
                None;
            let mut poll = tokio::time::interval(Duration::from_millis(50));
            poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let mut detached = None;
                let request = tokio::select! {
                    biased;
                    command = commands.recv() => match command {
                        Some(Command::Answer(sdp, done)) if answer.is_none() => {
                            answer = Some(done);
                            Request::Answer(sdp)
                        }
                        Some(Command::Controls(controls)) => Request::Controls(controls),
                        Some(Command::Detach(ticket,done)) => {
                            detached = Some(done);
                            Request::Detach(ticket)
                        }
                        Some(Command::Answer(..)) => anyhow::bail!("Duplicate voice answer"),
                        None => return Ok(()),
                    },
                    _ = poll.tick() => Request::Inspect,
                };
                let reply = tokio::time::timeout(Duration::from_secs(5), async {
                    transmit(&mut stream, &request).await?;
                    receive(&mut stream).await
                })
                .await??;
                match reply {
                    Reply::State(audio, result) => {
                        state
                            .microphone
                            .fetch_max(audio.microphone_peak, Ordering::Release);
                        state
                            .speaker
                            .fetch_max(audio.speaker_peak, Ordering::Release);
                        if let Some(result) = result
                            && let Some(done) = answer.take()
                        {
                            let _ = done.send(result);
                        }
                    }
                    Reply::Detached => {
                        let Some(done) = detached else {
                            anyhow::bail!("Unexpected voice detach")
                        };
                        let _ = done.send(());
                        return Ok(());
                    }
                    Reply::Error(error) => return Err(error.into()),
                    _ => anyhow::bail!("Invalid voice control reply"),
                }
            }
        };
        if let Ok(Err(error)) = Abortable::new(task, stopped).await {
            let failure = error
                .downcast_ref::<ConnectionError>()
                .copied()
                .unwrap_or(ConnectionError::AudioSession);
            *state
                .error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((failure, failure.to_string()));
        }
    }
}

#[cfg(unix)]
impl RealtimeWebrtcSessionHandle {
    pub fn can_transfer_media(&self) -> bool {
        self.0.media.is_some() && !self.0.stop.is_aborted() && !self.0.sender.is_closed()
    }

    pub fn media_ticket(&self, client: [u8; 16], worker: [u8; 16]) -> Result<MediaTicket> {
        let (path, generation) = self
            .0
            .media
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Voice requires a media worker"))?;
        Ok(MediaTicket {
            path: path.clone(),
            generation: generation
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Voice generation exhausted"))?,
            client,
            worker,
            controls: *self
                .0
                .controls
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        })
    }

    pub async fn detach_media(&self, ticket: MediaTicket) -> Result<()> {
        let (done, reply) = tokio::sync::oneshot::channel();
        self.0
            .sender
            .try_send(Command::Detach(ticket, done))
            .map_err(|_| anyhow::anyhow!("Voice controls are busy"))?;
        reply.await?;
        Ok(())
    }

    async fn serve_controls(
        &self,
        mut stream: tokio::net::UnixStream,
        listener: tokio::net::UnixListener,
    ) -> Result<()> {
        let mut generation = 0_u64;
        let mut answer = None;
        let mut connected = false;
        loop {
            let request = receive(&mut stream).await?;
            if let Some((error, _)) = self.take_error() {
                return transmit(&mut stream, &Reply::Error(error)).await;
            }
            match request {
                Request::Answer(sdp) if answer.is_none() && !connected => {
                    let (done, reply) = blocking::sync_channel(1);
                    self.send(Command::Answer(sdp, done))?;
                    answer = Some(reply);
                }
                Request::Controls(controls) => {
                    let mut current = self
                        .0
                        .controls
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *current = controls;
                    self.send(Command::Controls(controls))?;
                }
                Request::Inspect => {}
                Request::Detach(ticket)
                    if connected
                        && ticket.generation
                            == generation
                                .checked_add(1)
                                .ok_or_else(|| anyhow::anyhow!("Voice generation exhausted"))? =>
                {
                    anyhow::ensure!(
                        Some(ticket.path.as_path()) == listener.local_addr()?.as_pathname()
                            && ticket.controls
                                == *self
                                    .0
                                    .controls
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                        "Voice attachment does not match the call"
                    );
                    transmit(&mut stream, &Reply::Detached).await?;
                    drop(stream);
                    stream =
                        tokio::time::timeout(Duration::from_secs(120), ticket.accept(&listener))
                            .await??;
                    generation = ticket.generation;
                    continue;
                }
                _ => anyhow::bail!("Invalid voice control"),
            }
            let result = match answer.as_ref().map(blocking::Receiver::try_recv) {
                Some(Ok(result)) => {
                    connected = result.is_ok();
                    answer = None;
                    Some(result)
                }
                Some(Err(blocking::TryRecvError::Disconnected)) => {
                    Some(Err(ConnectionError::Failed))
                }
                _ => None,
            };
            let peaks = crate::AudioState {
                microphone_peak: self.take_microphone_peak(),
                speaker_peak: self.take_speaker_peak(),
            };
            transmit(&mut stream, &Reply::State(peaks, result)).await?;
        }
    }
}

#[cfg(unix)]
impl MediaTicket {
    async fn accept(&self, listener: &tokio::net::UnixListener) -> Result<tokio::net::UnixStream> {
        use tokio::io::AsyncReadExt;
        use tokio::io::AsyncWriteExt;
        loop {
            let (mut stream, _) = listener.accept().await?;
            let authorize = async {
                let mut proof = [0; 16];
                stream.read_exact(&mut proof).await?;
                anyhow::ensure!(proof == self.client, "Invalid voice ticket");
                stream.write_all(&self.worker).await?;

                Ok::<_, anyhow::Error>(())
            };
            if matches!(
                tokio::time::timeout(Duration::from_secs(5), authorize).await,
                Ok(Ok(()))
            ) && matches!(stream.read_u8().await, Ok(1))
            {
                return Ok(stream);
            }
        }
    }

    pub async fn attach(
        self,
    ) -> Result<(
        RealtimeWebrtcSessionHandle,
        tokio::sync::oneshot::Sender<()>,
    )> {
        use tokio::io::AsyncReadExt;
        use tokio::io::AsyncWriteExt;
        let mut stream = tokio::net::UnixStream::connect(&self.path).await?;
        stream.write_all(&self.client).await?;
        let mut proof = [0; 16];
        stream.read_exact(&mut proof).await?;
        anyhow::ensure!(proof == self.worker, "Invalid voice worker");
        let (handle, controller) = Controller::new(self.path, self.generation, self.controls);
        let (commit, confirmed) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            if confirmed.await.is_ok() && stream.write_u8(1).await.is_ok() {
                controller.run(stream).await;
            }
        });
        Ok((handle, commit))
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
