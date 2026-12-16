//! [ag] One private worker owns each local terminal. A daemon can detach and give
//! its successor the last accepted output sequence without restarting the command.

use anyhow::{Context, Result, ensure};
use codex_sandboxing::SandboxType;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;

mod client;
pub(crate) mod guard;
mod ownership;
pub(crate) mod proxy;
mod remote;
pub(crate) mod response;
pub(super) use remote::start as start_remote;
#[cfg(test)]
mod tests;
pub(super) use client::Client;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::time::timeout;
use uuid::Uuid;

const FLAG: &str = "--codex-managed-terminal";
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
const ATTACH_WINDOW: Duration = Duration::from_secs(120);

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Ticket {
    path: PathBuf,
    nonce: Uuid,
    #[serde(default)]
    generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) guard: Option<guard::Guard>,
    pub(super) sequence: u64,
    pub(super) turn: String,
    pub(super) started_ms: i64,
    pub(super) sandbox: Option<SandboxType>,
}

impl Ticket {
    pub(super) fn reserve(&self) -> std::io::Result<std::fs::File> {
        let lease = std::fs::File::open(self.path.with_file_name("lease"))?;
        lease.lock_shared()?;
        Ok(lease)
    }
}

#[derive(Serialize, Deserialize)]
enum Backend {
    Local(Launch),
    Proxy(Box<proxy::Plan>),
    Remote(Box<remote::Launch>),
    Response(Box<response::Launch>),
    Voice(Box<crate::realtime_conversation::worker::Launch>),
    Websocket(Box<response::websocket::Launch>),
}

#[derive(Serialize, Deserialize)]
struct Launch {
    program: std::ffi::OsString,
    args: Vec<String>,
    cwd: PathBuf,
    env: HashMap<String, String>,
    arg0: Option<String>,
    tty: bool,
    sandbox: SandboxType,
    fds: Vec<i32>,
    turn: String,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Request {
    Consumed(u64),
    Write(Vec<u8>),
    Interrupt,
    Stop,
    Graceful,
    ExitReceipt,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Event {
    Output { sequence: u64, data: Vec<u8> },
    Reply(bool),
    Exit(i32),
    Failed(String),
    Denied,
}

pub(crate) struct Link {
    proposal: Option<ownership::Proposal>,
    pub(crate) reader: Lines<BufReader<OwnedReadHalf>>,
    pub(crate) writer: OwnedWriteHalf,
}

impl Link {
    pub(crate) fn new(socket: UnixStream) -> Self {
        let (reader, writer) = socket.into_split();
        Self {
            proposal: None,
            reader: BufReader::new(reader).lines(),
            writer,
        }
    }
}

pub(crate) async fn send(writer: &mut OwnedWriteHalf, value: &impl Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec(value)?;
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    Ok(())
}

pub(crate) async fn receive<T: serde::de::DeserializeOwned>(
    reader: &mut Lines<BufReader<OwnedReadHalf>>,
) -> Result<T> {
    let line = reader
        .next_line()
        .await?
        .context("Terminal connection closed")?;
    serde_json::from_str(&line).context("Invalid terminal message")
}

// [ag] The standalone app server registers its own executable in managed mode.
pub fn enable_managed_workers() -> Result<()> {
    let _ = EXECUTABLE.set(std::env::current_exe()?.canonicalize()?);
    Ok(())
}

pub fn command_worker() -> Result<bool> {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(FLAG)) {
        if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("app-server")) {
            enable_managed_workers()?;
        }
        return Ok(false);
    }
    // SAFETY: fcntl duplicates the inherited socket and prevents inheritance by the command.
    let fd = unsafe { libc::fcntl(0, libc::F_DUPFD_CLOEXEC, 3) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: This worker owns the duplicate exclusively.
    let stream = unsafe { std::os::unix::net::UnixStream::from_raw_fd(fd) };
    stream
        .peer_addr()
        .context("Terminal worker requires its private socket")?;
    stream.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async move { serve(Link::new(UnixStream::from_std(stream)?)).await })?;
    Ok(true)
}

pub(crate) fn enabled() -> bool {
    EXECUTABLE.get().is_some()
}

pub(super) async fn start(
    request: codex_sandboxing::SpawnRequest<'_>,
    turn: String,
) -> Result<(Ticket, Link)> {
    let fds = request.inherited_fds.as_slice().to_vec();
    let mut link = spawn_worker(&fds)?;
    let launch = Launch {
        program: request.program.to_owned(),
        args: request.args.to_vec(),
        cwd: request.cwd.to_owned(),
        env: request.env.clone(),
        arg0: request.arg0.clone(),
        tty: request.tty,
        sandbox: request.sandbox,
        fds,
        turn,
    };
    send(&mut link.writer, &Backend::Local(launch)).await?;
    let result: std::result::Result<Ticket, String> = receive(&mut link.reader).await?;
    Ok((result.map_err(anyhow::Error::msg)?, link))
}

pub(crate) async fn start_voice(
    launch: crate::realtime_conversation::worker::Launch,
    permit: codex_http_client::NetworkPermit,
) -> Result<Link> {
    let mut link = spawn_worker(&[])?;
    send(&mut link.writer, &Backend::Voice(Box::new(launch))).await?;
    guard::authorize(&mut link, permit).await?;
    Ok(link)
}

fn spawn_worker(fds: &[i32]) -> Result<Link> {
    let (parent, child) = std::os::unix::net::UnixStream::pair()?;
    parent.set_nonblocking(true)?;
    let link = Link::new(UnixStream::from_std(parent)?);
    ensure!(fds.iter().all(|fd| *fd > 2), "Invalid launch descriptor");
    let mut command = tokio::process::Command::new(
        EXECUTABLE
            .get()
            .context("Missing managed terminal executable")?,
    );
    command
        .arg(FLAG)
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    command.as_std_mut().process_group(0);
    let inherited = fds.to_vec();
    // SAFETY: only async-signal-safe operations run in the child before exec.
    unsafe {
        command.pre_exec(move || {
            for fd in &inherited {
                if libc::fcntl(*fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut worker = command.spawn().context("Cannot start terminal worker")?;
    drop(command);
    tokio::spawn(async move {
        let _ = worker.wait().await;
    });
    Ok(link)
}

pub(super) async fn attach(ticket: &Ticket) -> Result<Link> {
    let socket = UnixStream::connect(&ticket.path)
        .await
        .context("Cannot reconnect to the terminal worker")?;
    let mut link = Link::new(socket);
    let proposal = ownership::Proposal::for_ticket(ticket)?;
    send(&mut link.writer, &proposal).await?;
    link.proposal = Some(proposal);
    ensure!(
        timeout(Duration::from_secs(10), receive::<bool>(&mut link.reader)).await??,
        "Terminal worker rejected attachment"
    );
    Ok(link)
}

pub(crate) async fn serve_voice(
    mut link: Link,
    launch: crate::realtime_conversation::worker::Launch,
) -> Result<()> {
    let watch = guard::Watch::start(&mut link).await?;
    let permission = watch.guard.clone();
    tokio::select! {
        biased;
        _ = watch.revoked() => anyhow::bail!("Voice lost network permission"),
        result = crate::realtime_conversation::worker::serve(link,launch,permission) => result,
    }
}

async fn serve(mut link: Link) -> Result<()> {
    let (launch, mut proxy) = match receive::<Backend>(&mut link.reader).await? {
        Backend::Local(launch) => (launch, None),
        Backend::Proxy(plan) => {
            let runtime = match proxy::prepare(&mut link, *plan).await {
                Ok(runtime) => runtime,
                Err(error) => {
                    send(
                        &mut link.writer,
                        &std::result::Result::<(), _>::Err(error.to_string()),
                    )
                    .await?;
                    return Ok(());
                }
            };
            let launch: Launch = receive(&mut link.reader).await?;
            ensure!(
                launch.fds.is_empty(),
                "Unexpected file descriptors after proxy setup"
            );
            (launch, Some(runtime))
        }
        Backend::Remote(launch) => return remote::serve(link, *launch).await,
        Backend::Response(launch) => return response::serve(link, *launch).await,
        Backend::Voice(launch) => return serve_voice(link, *launch).await,
        Backend::Websocket(launch) => return response::websocket::serve(link, *launch).await,
    };
    let dir = tempfile::Builder::new()
        .prefix("cx-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let lease = std::fs::File::create_new(dir.path().join("lease"))?;
    let path = dir.path().join("io");
    let listener = UnixListener::bind(&path)?;
    let mut ticket = Ticket {
        path,
        nonce: Uuid::new_v4(),
        generation: Some(0),
        guard: None,
        sequence: 0,
        turn: launch.turn,
        sandbox: Some(launch.sandbox),
        started_ms: chrono::Utc::now().timestamp_millis(),
    };
    let result = codex_sandboxing::spawn_process(codex_sandboxing::SpawnRequest {
        program: &launch.program,
        args: &launch.args,
        cwd: &launch.cwd,
        env: &launch.env,
        arg0: &launch.arg0,
        tty: launch.tty,
        stdin_open: launch.tty,
        sandbox: launch.sandbox,
        windows_sandbox: None,
        inherited_fds: codex_utils_pty::ChildFds::Attached(&launch.fds),
    })
    .await;
    let mut child = match result {
        Ok(child) => child,
        Err(error) => {
            send(
                &mut link.writer,
                &std::result::Result::<Ticket, _>::Err(error.to_string()),
            )
            .await?;
            return Ok(());
        }
    };
    send(
        &mut link.writer,
        &std::result::Result::<_, String>::Ok(&ticket),
    )
    .await?;
    let mut pending = None;
    let mut exit = None;
    loop {
        match exchange(
            &mut link,
            &mut child,
            &mut ticket.sequence,
            &mut pending,
            &mut exit,
            &mut proxy,
        )
        .await
        {
            Ok(()) => return Ok(()),
            Err(_) => drop(link),
        }
        // The sender retains a shared file lock until promotion or rollback.
        // Reap abandoned workers only when neither server owns a snapshot.
        let connection = reconnect(&listener, &lease, &mut ticket, &mut pending);
        tokio::pin!(connection);
        let Some(next) = (tokio::select! {
            result = &mut connection => result?,
            () = proxy::denial(&mut proxy) => {
                child.session.terminate();
                connection.await?
            }
        }) else {
            return Ok(());
        };
        link = next;
    }
}

async fn reconnect(
    listener: &UnixListener,
    lease: &std::fs::File,
    ticket: &mut Ticket,
    pending: &mut Option<Vec<u8>>,
) -> Result<Option<Link>> {
    loop {
        match timeout(ATTACH_WINDOW, listener.accept()).await {
            Ok(stream) => {
                let (socket, _) = stream?;
                let mut next = Link::new(socket);
                if ownership::accept(&mut next, ticket, pending).await.is_ok() {
                    return Ok(Some(next));
                }
            }
            Err(_) => match lease.try_lock() {
                Ok(()) => return Ok(None),
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(std::fs::TryLockError::Error(error)) => return Err(error.into()),
            },
        }
    }
}

async fn exchange(
    link: &mut Link,
    child: &mut codex_utils_pty::SpawnedProcess,
    sequence: &mut u64,
    pending: &mut Option<Vec<u8>>,
    exit: &mut Option<i32>,
    proxy: &mut Option<proxy::Runtime>,
) -> Result<()> {
    let mut sent = false;
    loop {
        if let Some(reason) = proxy.as_ref().and_then(|runtime| runtime.denied.as_ref()) {
            send(&mut link.writer, &Event::Failed(reason.clone())).await?;
            return Ok(());
        }
        if !sent && let Some(data) = pending.as_ref() {
            send(
                &mut link.writer,
                &Event::Output {
                    sequence: *sequence + 1,
                    data: data.clone(),
                },
            )
            .await?;
            sent = true;
        }
        let closed = child.stdout_rx.is_closed()
            && child.stdout_rx.is_empty()
            && child.stderr_rx.is_closed()
            && child.stderr_rx.is_empty();
        if !sent
            && closed
            && let Some(code) = exit
        {
            send(&mut link.writer, &Event::Exit(*code)).await?;
            loop {
                match receive::<Request>(&mut link.reader).await? {
                    Request::ExitReceipt => break,
                    Request::Stop | Request::Graceful => return Ok(()),
                    _ => send(&mut link.writer, &Event::Reply(false)).await?,
                }
            }
            return Ok(());
        }
        tokio::select! {
            biased;
            () = proxy::denial(proxy) => child.session.terminate(),
            result=receive::<Request>(&mut link.reader)=>{
                let ok=match result? {
                    Request::Consumed(id)=>{
                        ensure!(sent && id==*sequence+1,"Unexpected terminal receipt");
                        *sequence=id;
                        *pending=None;
                        sent=false;
                        continue
                    }
                    Request::Write(data)=>child.session.writer_sender().try_send(data).is_ok(),
                    Request::Interrupt=>child.session.signal(codex_utils_pty::ProcessSignal::Interrupt).is_ok(),
                    Request::Stop=>{child.session.terminate();true}
                    Request::Graceful=>{child.session.terminate_gracefully().await;true}
                    Request::ExitReceipt=>anyhow::bail!("Premature exit receipt"),
                };
                send(&mut link.writer,&Event::Reply(ok)).await?;
            }
            chunk=child.stdout_rx.recv(),if !sent && (!child.stdout_rx.is_closed()||!child.stdout_rx.is_empty())=>{*pending=chunk;}
            chunk=child.stderr_rx.recv(),if !sent && (!child.stderr_rx.is_closed()||!child.stderr_rx.is_empty())=>{*pending=chunk;}
            code=&mut child.exit_rx,if exit.is_none()=>{*exit=Some(code.unwrap_or(-1));}
        }
    }
}
