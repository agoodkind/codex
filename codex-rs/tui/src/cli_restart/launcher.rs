//! [ag] A single launcher supervises consecutive client updates on the same terminal.
//! The daemon continues running while each replacement reconnects. Drafts stay in memory.

use super::MAX_TRANSFER;
use super::Restart;
use super::Session;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::io::Read;
use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::fd::FromRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;
use std::time::Duration;

const CHANNEL: &str = "CODEX_CLI_RESTART_FD";
const SUPERVISOR: &str = "CODEX_CLI_SUPERVISOR_CHILD";
const READY: u8 = 1;
const READY_WITH_VOICE: u8 = 2;
const MEDIA: &str = "CODEX_CLI_MEDIA_WORKER";
const REAP_MEDIA: &str = "CODEX_CLI_MEDIA_CHILD";
static MEDIA_CHILD: AtomicU32 = AtomicU32::new(0);
static VOICE: Mutex<Option<tokio::sync::oneshot::Sender<()>>> = Mutex::new(None);

pub(crate) fn start_media(
    abort: futures::future::AbortRegistration,
    selection: codex_realtime_webrtc::AudioDeviceSelection,
    call: codex_realtime_webrtc::VoiceCall,
) -> Result<codex_realtime_webrtc::StartedRealtimeWebrtcSession> {
    use codex_realtime_webrtc::RealtimeWebrtcSession;
    use std::process::Stdio;
    let Some(executable) = original_executable() else {
        return RealtimeWebrtcSession::start(abort, selection, call);
    };
    let (socket, endpoint) = UnixStream::pair()?;
    let fd = endpoint.as_raw_fd();
    let mut command = Command::new(executable);
    command
        .env(CHANNEL, fd.to_string())
        .env(MEDIA, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    // SAFETY: Only the media process inherits this private control socket.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    drop(endpoint);
    let pid = child.id();
    MEDIA_CHILD.store(pid, Ordering::Release);
    std::thread::Builder::new()
        .name("voice-wait".into())
        .spawn(move || {
            if let Err(error) = child.wait() {
                tracing::warn!(%error, "Cannot reap the voice worker");
            }
            let _ = MEDIA_CHILD.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Acquire);
        })?;
    RealtimeWebrtcSession::start_media(socket, abort, selection, call)
}

fn serve_media(socket: UnixStream) -> Result<()> {
    use codex_realtime_webrtc::RealtimeWebrtcSession;
    let directory = tempfile::Builder::new().prefix("codex-voice-").tempdir()?;
    socket.set_nonblocking(true)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let path = directory.path().join("media");
            codex_uds::prepare_private_socket_directory(directory.path()).await?;
            let listener = tokio::net::UnixListener::bind(path)?;
            let lock = crate::session_lock::observe().await?;
            RealtimeWebrtcSession::serve_media(
                tokio::net::UnixStream::from_std(socket)?,
                listener,
                lock,
            )
            .await
        })
}

pub(crate) fn resume_media(commit: tokio::sync::oneshot::Sender<()>) {
    *VOICE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(commit);
}
const START_TIMEOUT: Duration = Duration::from_secs(120);
// Resolve the launch symlink before an installer can select the next release.
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
static PARENT: OnceLock<UnixStream> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static TICKETS: Mutex<Option<std::collections::HashMap<codex_protocol::ThreadId, uuid::Uuid>>> =
    Mutex::new(None);
static FAILED: OnceLock<PathBuf> = OnceLock::new();
static NEXT: Mutex<Option<Restart>> = Mutex::new(None);

pub(crate) fn original_executable() -> Option<&'static Path> {
    EXECUTABLE.get().map(|path| path.as_path())
}

pub(crate) fn enabled() -> bool {
    EXECUTABLE.get().is_some()
}
pub(crate) fn resuming() -> bool {
    PARENT.get().is_some()
}
pub(crate) fn failed_candidate() -> Option<&'static Path> {
    FAILED.get().map(|path| path.as_path())
}

fn write_frame(mut socket: &UnixStream, data: &[u8]) -> Result<()> {
    ensure!(data.len() <= MAX_TRANSFER, "CLI restart data is too large");
    socket.write_all(&(data.len() as u64).to_be_bytes())?;
    socket.write_all(data)?;
    Ok(())
}

fn read_frame(mut socket: &UnixStream) -> Result<Vec<u8>> {
    let mut bytes = [0u8; 8];
    socket.read_exact(&mut bytes)?;
    let size = usize::try_from(u64::from_be_bytes(bytes))?;
    ensure!(size <= MAX_TRANSFER, "Invalid CLI restart data size");
    let mut data = vec![0; size];
    socket.read_exact(&mut data)?;
    Ok(data)
}

/// Call once at the start of the interactive executable before starting threads.
pub fn initialize() -> Result<()> {
    let _ = EXECUTABLE.set(std::env::current_exe()?.canonicalize()?);
    let Some(value) = std::env::var_os(CHANNEL) else {
        return Ok(());
    };
    // SAFETY: main initializes the channel before spawning threads or helpers.
    unsafe {
        std::env::remove_var(CHANNEL);
    }
    let fd: i32 = value
        .to_str()
        .context("Invalid CLI restart descriptor")?
        .parse()?;
    ensure!(fd > 2, "Invalid CLI restart descriptor");
    // SAFETY: fcntl checks the descriptor and returns a fresh owned copy on success.
    let owned = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
    if owned < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: the duplicate belongs exclusively to this stream.
    let socket = unsafe { UnixStream::from_raw_fd(owned) };
    socket
        .peer_addr()
        .context("Expected a local CLI restart socket")?;
    // SAFETY: the launcher passes a dedicated endpoint for this process.
    unsafe {
        libc::close(fd);
    }
    if std::env::var_os(MEDIA).is_some() {
        // SAFETY: Initialization precedes all worker threads.
        unsafe { std::env::remove_var(MEDIA) };
        serve_media(socket)?;
        std::process::exit(0);
    }
    if let Some(child) = std::env::var_os(SUPERVISOR) {
        // SAFETY: the launcher has not started any threads.
        unsafe { std::env::remove_var(SUPERVISOR) };
        let pid = child
            .to_str()
            .context("Invalid child PID")?
            .parse::<libc::pid_t>()?;
        ensure!(pid > 1, "Invalid child PID");
        // [ag] exec replaces the thread that waited for the original media process.
        if let Some(media) = std::env::var_os(REAP_MEDIA) {
            // SAFETY: The launcher has not started the waiter yet.
            unsafe { std::env::remove_var(REAP_MEDIA) };
            let media = media
                .to_str()
                .context("Invalid voice process ID")?
                .parse::<libc::pid_t>()?;
            ensure!(media > 1 && media != pid, "Invalid voice process ID");
            MEDIA_CHILD.store(media as u32, Ordering::Release);
            std::thread::Builder::new()
                .name("voice-wait".into())
                .spawn(move || {
                    if let Err(error) = wait_for_child(media)
                        && error.raw_os_error() != Some(libc::ECHILD)
                    {
                        tracing::warn!(%error, "Cannot reap the voice worker");
                    }
                    MEDIA_CHILD.store(0, Ordering::Release);
                })?;
        }
        let incoming = read_frame(&socket);
        return supervise(next_request(incoming, wait_for_child(pid)?)?);
    }
    socket.set_read_timeout(Some(START_TIMEOUT))?;
    let failed: Option<PathBuf> = serde_json::from_slice(&read_frame(&socket)?)?;
    if let Some(path) = failed {
        let _ = FAILED.set(path);
    }
    let session: Session = serde_json::from_slice(&read_frame(&socket)?)?;
    *TICKETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(
        session
            .temporary
            .iter()
            .map(|(id, memory)| (*id, memory.ticket))
            .collect(),
    );
    *SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(session);
    PARENT
        .set(socket)
        .map_err(|_| anyhow::anyhow!("CLI restart channel already initialized"))?;
    Ok(())
}

pub(crate) fn unfocused() -> bool {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .is_some_and(|session| session.unfocused)
}

pub(crate) fn take_resume_token() -> Option<String> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_mut()?
        .resume_token
        .take()
}

pub(crate) fn restart_ticket(id: codex_protocol::ThreadId) -> Option<uuid::Uuid> {
    TICKETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()?
        .get(&id)
        .copied()
}

pub(crate) fn take_voice(
    root: codex_protocol::ThreadId,
    home: &Path,
) -> Option<super::VoiceReplay> {
    let mut session = SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let session = session.as_mut()?;
    if session.home != home || session.root() != root {
        return None;
    }
    Some(std::mem::take(&mut session.voice))
}

pub(crate) fn take_session() -> Option<Session> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
}

pub(crate) fn acknowledge() -> Result<()> {
    TICKETS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(mut socket) = PARENT.get() {
        if let Some(commit) = VOICE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            socket.write_all(&[READY_WITH_VOICE])?;
            commit
                .send(())
                .map_err(|_| anyhow::anyhow!("Voice control restore failed"))?;
        } else {
            socket.write_all(&[READY])?;
        }
    }
    Ok(())
}

pub fn request(next: Restart) -> Result<()> {
    *NEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(next);
    Ok(())
}

fn launch(
    executable: &Path,
    restart: &Restart,
    failed: Option<&Path>,
) -> Result<(Child, UnixStream)> {
    let alias = codex_app_server_client::app_server_control_socket_path(&restart.home)?;
    retry_after_socket_change(alias.as_path(), || {
        launch_once(executable, restart, failed, alias.as_path())
    })
}

// A failed client has already exited before we try the new server with the original draft.
fn retry_after_socket_change<T>(alias: &Path, mut start: impl FnMut() -> Result<T>) -> Result<T> {
    let identity = || std::fs::metadata(alias).map(|info| (info.dev(), info.ino()));
    let before = identity()?;
    match start() {
        Err(error) if identity().is_ok_and(|after| after != before) => {
            tracing::info!(%error, "The daemon socket changed during CLI startup. Retrying the new server.");
            start()
        }
        result => result,
    }
}

fn launch_once(
    executable: &Path,
    restart: &Restart,
    failed: Option<&Path>,
    alias: &Path,
) -> Result<(Child, UnixStream)> {
    let (mut socket, endpoint) = UnixStream::pair()?;
    socket.set_read_timeout(Some(START_TIMEOUT))?;
    socket.set_write_timeout(Some(START_TIMEOUT))?;
    let fd = endpoint.as_raw_fd();
    let mut command = Command::new(executable);
    command
        .current_dir(&restart.cwd)
        .env(CHANNEL, fd.to_string())
        .arg("--remote")
        .arg(format!("unix://{}", alias.display()));
    if restart.inline {
        command.arg("--no-alt-screen");
    }
    command.arg("resume").arg(restart.thread.to_string());
    // SAFETY: only the child inherits the dedicated socket. fcntl is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .context("Cannot start the replacement CLI")?;
    drop(endpoint);
    let started = (|| -> Result<()> {
        write_frame(&socket, &serde_json::to_vec(&failed)?)?;
        write_frame(&socket, restart.input.as_bytes())?;
        let mut reply = [0];
        socket.read_exact(&mut reply)?;
        ensure!(
            reply
                == [if restart.active_voice {
                    READY_WITH_VOICE
                } else {
                    READY
                }],
            "The replacement CLI did not confirm startup"
        );
        socket.set_read_timeout(None)?;
        Ok(())
    })();
    if let Err(error) = started {
        if child.try_wait()?.is_none() {
            child.kill()?;
        }
        child.wait()?;
        return Err(error);
    }
    Ok((child, socket))
}

/// Run after the old client releases its terminal and app-server connection.
pub fn finish() -> Result<()> {
    let Some(first) = NEXT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    else {
        return Ok(());
    };
    if let Some(socket) = PARENT.get() {
        return write_frame(socket, &serde_json::to_vec(&first)?);
    }
    supervise(first)
}

fn wait_for_child(pid: libc::pid_t) -> std::io::Result<ExitStatus> {
    let mut status = 0;
    loop {
        // SAFETY: the original shell child still owns the CLI after exec.
        let result = unsafe { libc::waitpid(pid, &mut status, 0) };
        if result == pid {
            return Ok(ExitStatus::from_raw(status));
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn next_request(incoming: Result<Vec<u8>>, exit: ExitStatus) -> Result<Restart> {
    match incoming {
        Ok(data) if exit.success() => Ok(serde_json::from_slice(&data)?),
        _ => std::process::exit(exit.code().unwrap_or(1)),
    }
}

#[cfg(test)]
#[test]
fn ag_background_restart_retries_failed_start_only_on_socket_change() -> Result<()> {
    use std::os::unix::net::UnixListener;
    let home = tempfile::tempdir()?;
    let alias = home.path().join("public");
    let successor = home.path().join("successor");
    let _first = UnixListener::bind(&alias)?;
    let _next = UnixListener::bind(&successor)?;
    let mut attempts = 0;
    retry_after_socket_change(&alias, || {
        attempts += 1;
        if attempts == 1 {
            std::fs::rename(&successor, &alias)?;
            anyhow::bail!("first server closed")
        }
        Ok(())
    })?;
    assert_eq!(attempts, 2);
    let failed: Result<()> = retry_after_socket_change(&alias, || {
        attempts += 1;
        anyhow::bail!("candidate failed")
    });
    assert!(failed.is_err());
    assert_eq!(attempts, 3);
    Ok(())
}

// [ag] Keep the terminal's foreground process and its live child, but release
// the superseded executable. Only a client that restored its draft can signal ready.
fn replace_launcher(executable: &Path, child: &Child, socket: &UnixStream) -> std::io::Error {
    let fd = socket.as_raw_fd();
    let mut command = Command::new(executable);
    command
        .env(CHANNEL, fd.to_string())
        .env(SUPERVISOR, child.id().to_string());
    let media = MEDIA_CHILD.load(Ordering::Acquire);
    if media > 1 {
        command.env(REAP_MEDIA, media.to_string());
    }
    // SAFETY: only fcntl runs before exec. The new launcher immediately changes
    // the socket back to close-on-exec before starting any more clients.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let error = command.exec();
    // SAFETY: exec failed and the launcher still owns this socket.
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return std::io::Error::last_os_error();
    }
    error
}

fn supervise(first: Restart) -> Result<()> {
    let mut previous = EXECUTABLE
        .get()
        .context("Missing original CLI path")?
        .clone();
    let mut version = crate::cli_version().to_owned();
    let mut next = first;
    loop {
        let attempt =
            crate::fork_update::revalidate_for(&next.candidate, &version).and_then(|()| {
                let new_version =
                    codex_app_server_daemon::fork_release::executable_version(&next.candidate)?;
                let started = launch(&next.candidate, &next, None)?;
                Ok((new_version, started))
            });
        let (mut child, socket) = match attempt {
            Ok((new_version, started)) => {
                let error = replace_launcher(&next.candidate, &started.0, &started.1);
                // Do not kill the working terminal if exec fails.
                tracing::error!(%error, "The launcher could not replace its executable");
                previous = next.candidate.clone();
                version = new_version;
                started
            }
            Err(error) => {
                tracing::warn!(%error,"The replacement CLI failed to start. Reopening the previous CLI.");
                if let Err(rollback) = crate::fork_update::rollback(&previous, &next.candidate) {
                    tracing::error!(%rollback,"Could not select the previous CLI for future launches");
                }
                launch(&previous, &next, Some(&next.candidate))
                    .context("Cannot restore the previous CLI")?
            }
        };
        drop(next);
        // Wait for either a normal terminal exit or the next upgrade request.
        let incoming = read_frame(&socket);
        next = next_request(incoming, child.wait()?)?;
    }
}
