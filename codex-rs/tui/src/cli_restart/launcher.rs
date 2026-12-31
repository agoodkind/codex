//! [ag] A single launcher supervises consecutive client updates on the same terminal.
//! The daemon continues running while each replacement reconnects. Drafts stay in memory.

use super::MAX_TRANSFER;
use super::Restart;
use super::Session;
#[cfg(target_os = "macos")]
use crate::fork_update::fixed;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::io::Read;
use std::io::Write;
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::fd::FromRawFd;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;
#[cfg(windows)]
use std::net::TcpListener;
#[cfg(windows)]
use std::net::TcpStream;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::ExitStatus;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(unix)]
type Channel = UnixStream;
#[cfg(windows)]
type Channel = TcpStream;

#[cfg(unix)]
const CHANNEL: &str = "CODEX_CLI_RESTART_FD";
#[cfg(unix)]
const SUPERVISOR: &str = "CODEX_CLI_SUPERVISOR_CHILD";
#[cfg(windows)]
const CHANNEL_ADDR: &str = "CODEX_CLI_RESTART_ADDR";
#[cfg(windows)]
const CHANNEL_TOKEN: &str = "CODEX_CLI_RESTART_TOKEN";
const READY: u8 = 1;
const START_TIMEOUT: Duration = Duration::from_secs(120);
// Resolve the launch symlink before an installer can select the next release.
static EXECUTABLE: OnceLock<PathBuf> = OnceLock::new();
static PARENT: OnceLock<Channel> = OnceLock::new();
static SESSION: Mutex<Option<Session>> = Mutex::new(None);
static TICKETS: Mutex<Option<std::collections::HashMap<codex_protocol::ThreadId, uuid::Uuid>>> =
    Mutex::new(None);
static FAILED: OnceLock<PathBuf> = OnceLock::new();
#[cfg(target_os = "macos")]
static FAILED_STAMP: OnceLock<fixed::Stamp> = OnceLock::new();
static NEXT: Mutex<Option<Restart>> = Mutex::new(None);

// [ag] Only a replacement CLI on the private launcher socket can reuse this identity.
static TASK_TOOL_TOKEN: OnceLock<uuid::Uuid> = OnceLock::new();

pub(crate) fn task_tool_token() -> Option<uuid::Uuid> {
    TASK_TOOL_TOKEN.get().copied()
}

pub(crate) fn original_executable() -> Option<&'static Path> {
    EXECUTABLE.get().map(PathBuf::as_path)
}

pub(crate) fn enabled() -> bool {
    EXECUTABLE.get().is_some()
}
pub(crate) fn resuming() -> bool {
    PARENT.get().is_some()
}
pub(crate) fn failed_candidate() -> Option<&'static Path> {
    let path = FAILED.get()?;
    #[cfg(target_os = "macos")]
    if let Some(stamp) = FAILED_STAMP.get()
        && stamp.check(path).is_err()
    {
        return None;
    }
    Some(path.as_path())
}

fn write_frame(mut socket: &Channel, data: &[u8]) -> Result<()> {
    ensure!(data.len() <= MAX_TRANSFER, "CLI restart data is too large");
    socket.write_all(&(data.len() as u64).to_be_bytes())?;
    socket.write_all(data)?;
    Ok(())
}

fn read_frame(mut socket: &Channel) -> Result<Vec<u8>> {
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
    let Some(socket) = open_inherited_channel()? else {
        return Ok(());
    };
    #[cfg(unix)]
    if let Some(child) = std::env::var_os(SUPERVISOR) {
        // SAFETY: the launcher has not started any threads.
        unsafe { std::env::remove_var(SUPERVISOR) };
        let pid = child
            .to_str()
            .context("Invalid child PID")?
            .parse::<libc::pid_t>()?;
        ensure!(pid > 1, "Invalid child PID");
        let incoming = read_frame(&socket);
        return supervise(next_request(incoming, wait_for_child(pid)?)?);
    }
    socket.set_read_timeout(Some(START_TIMEOUT))?;
    let failed: Option<PathBuf> = serde_json::from_slice(&read_frame(&socket)?)?;
    if let Some(path) = failed {
        #[cfg(target_os = "macos")]
        if let Ok(stamp) = fixed::Stamp::read(&path) {
            let _ = FAILED_STAMP.set(stamp);
        }
        let _ = FAILED.set(path);
    }
    let mut session: Session = serde_json::from_slice(&read_frame(&socket)?)?;
    if failed_candidate().is_none()
        && session
            .previous_version
            .as_deref()
            .is_some_and(|previous| previous != codex_build_info::runtime_version())
    {
        crate::fork_update::begin_restart(
            session.thread,
            session.interrupted_turn.clone(),
            session.restart_started_ms,
        );
    }
    crate::dynamic_tools_mcp::restore_callers(std::mem::take(&mut session.task_tool_callers))?;
    if let Some(token) = session.task_tool_token {
        TASK_TOOL_TOKEN
            .set(token)
            .map_err(|_| anyhow::anyhow!("CLI task tools already started"))?;
    }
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

pub(crate) fn inherits_screen() -> bool {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .is_some_and(|session| session.keep_screen)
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

pub(crate) fn restart_turns(
    home: &Path,
) -> std::collections::HashMap<codex_protocol::ThreadId, String> {
    SESSION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .filter(|session| session.home == home)
        .map(|session| session.recovery_turns.clone())
        .unwrap_or_default()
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
        socket.write_all(&[READY])?;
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
    screen: &std::cell::Cell<bool>,
) -> Result<(Child, Channel)> {
    let alias = codex_app_server_client::app_server_control_socket_path(&restart.home)?;
    retry_after_socket_change(alias.as_path(), || {
        if restart.keep_screen && !screen.get() {
            // A previous startup attempt already returned to the shell.
            let mut session: Session = serde_json::from_str(&restart.input)?;
            session.keep_screen = false;
            let input = serde_json::to_string(&session)?;
            return launch_once(executable, restart, failed, alias.as_path(), &input);
        }
        let result = launch_once(executable, restart, failed, alias.as_path(), &restart.input);
        if result.is_err() && screen.replace(false) {
            crate::tui::restore_restart_screen()?;
        }
        result
    })
}

// A failed client has already exited before we try the new server with the original draft.
fn retry_after_socket_change<T>(alias: &Path, mut start: impl FnMut() -> Result<T>) -> Result<T> {
    #[cfg(unix)]
    let identity = || std::fs::metadata(alias).map(|info| (info.dev(), info.ino()));
    #[cfg(not(unix))]
    let identity = || {
        std::fs::metadata(alias)
            .map(|info| (info.len(), info.modified().ok(), info.created().ok()))
    };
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
    input: &str,
) -> Result<(Child, Channel)> {
    let mut command = Command::new(executable);
    command
        .current_dir(&restart.cwd)
        .arg("--remote")
        .arg(format!("unix://{}", alias.display()));
    if restart.inline {
        command.arg("--no-alt-screen");
    }
    command.arg("resume").arg(restart.thread.to_string());
    let (mut child, mut socket) = spawn_with_channel(command)?;
    let started = (|| -> Result<()> {
        write_frame(&socket, &serde_json::to_vec(&failed)?)?;
        write_frame(&socket, input.as_bytes())?;
        let mut reply = [0];
        socket
            .read_exact(&mut reply)
            .context("The CLI closed before it reopened the chat")?;
        ensure!(
            reply == [READY],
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

#[cfg(unix)]
fn spawn_with_channel(mut command: Command) -> Result<(Child, Channel)> {
    let (socket, endpoint) = UnixStream::pair()?;
    socket.set_read_timeout(Some(START_TIMEOUT))?;
    socket.set_write_timeout(Some(START_TIMEOUT))?;
    let fd = endpoint.as_raw_fd();
    command.env(CHANNEL, fd.to_string());
    // SAFETY: only the child inherits the dedicated socket. fcntl is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command
        .spawn()
        .context("Cannot start the replacement CLI")?;
    drop(endpoint);
    Ok((child, socket))
}

#[cfg(windows)]
fn spawn_with_channel(mut command: Command) -> Result<(Child, Channel)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    command
        .env(CHANNEL_ADDR, addr.to_string())
        .env(CHANNEL_TOKEN, &token);
    let mut child = command
        .spawn()
        .context("Cannot start the replacement CLI")?;
    let accept = (|| -> Result<TcpStream> {
        let (mut socket, peer) = listener.accept()?;
        ensure!(peer.ip().is_loopback(), "Unexpected CLI restart peer");
        socket.set_read_timeout(Some(START_TIMEOUT))?;
        socket.set_write_timeout(Some(START_TIMEOUT))?;
        let mut received = vec![0u8; token.len()];
        socket.read_exact(&mut received)?;
        ensure!(
            received.as_slice() == token.as_bytes(),
            "Invalid CLI restart token"
        );
        Ok(socket)
    })();
    match accept {
        Ok(socket) => Ok((child, socket)),
        Err(error) => {
            if child.try_wait()?.is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
            Err(error)
        }
    }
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
        let result = serde_json::to_vec(&first)
            .map_err(anyhow::Error::from)
            .and_then(|data| write_frame(socket, &data));
        if result.is_err() && first.keep_screen {
            crate::tui::restore_after_exit()?;
        }
        return result;
    }
    supervise(first)
}

#[cfg(unix)]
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

#[cfg(all(test, unix))]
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
#[cfg(unix)]
fn replace_launcher(executable: &Path, child: &Child, socket: &UnixStream) -> std::io::Error {
    let fd = socket.as_raw_fd();
    let mut command = Command::new(executable);
    command
        .env(CHANNEL, fd.to_string())
        .env(SUPERVISOR, child.id().to_string());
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

fn rejected_config(
    cli: &Path,
    restart: &Restart,
) -> Option<codex_app_server_daemon::fork_release::ConfigRejected> {
    use codex_app_server_daemon::fork_release;
    let version = fork_release::executable_version(cli).ok()?;
    fork_release::check_config(cli, &version, &restart.home, &restart.cwd)
        .err()?
        .downcast()
        .ok()
}

enum Reopened<T> {
    Candidate(T),
    Previous(T, anyhow::Error),
}

#[derive(Debug)]
struct ReopenFailures {
    candidate: anyhow::Error,
    previous: anyhow::Error,
}

// [ag] The configuration can change while the terminal switches versions. Try the
// replacement again before closing a chat that the previous CLI cannot reopen.
fn reopen<T>(
    mut candidate: impl FnMut() -> Result<T>,
    previous: impl FnOnce() -> Result<T>,
) -> std::result::Result<Reopened<T>, ReopenFailures> {
    let first = match candidate() {
        Ok(started) => return Ok(Reopened::Candidate(started)),
        Err(error) => error,
    };
    let previous = match previous() {
        Ok(started) => return Ok(Reopened::Previous(started, first)),
        Err(error) => error,
    };
    match candidate() {
        Ok(started) => Ok(Reopened::Candidate(started)),
        Err(candidate) => Err(ReopenFailures {
            candidate,
            previous,
        }),
    }
}

#[cfg(test)]
#[test]
fn ag_restart_retries_the_replacement_after_both_versions_reject_the_config() {
    // The configuration changes format after the replacement first reads it.
    let mut attempts = 0;
    let reopened = reopen(
        || {
            attempts += 1;
            anyhow::ensure!(attempts > 1, "old format");
            Ok("replacement")
        },
        || anyhow::bail!("new format"),
    );
    assert!(matches!(reopened, Ok(Reopened::Candidate("replacement"))));
    let kept = reopen(|| anyhow::bail!("old format"), || Ok("previous"));
    assert!(matches!(kept, Ok(Reopened::Previous("previous", _))));
    let failed = reopen::<()>(
        || anyhow::bail!("replacement failed"),
        || anyhow::bail!("previous failed"),
    );
    let Err(failures) = failed else {
        panic!("both versions failed")
    };
    assert_eq!(failures.candidate.to_string(), "replacement failed");
    assert_eq!(failures.previous.to_string(), "previous failed");
}

fn supervise(first: Restart) -> Result<()> {
    let mut previous = EXECUTABLE
        .get()
        .context("Missing original CLI path")?
        .clone();
    let mut version = codex_build_info::runtime_version().to_owned();
    let mut next = first;
    loop {
        #[cfg(target_os = "macos")]
        let attempt = std::cell::OnceCell::new();
        let restored = std::cell::Cell::new(false);
        let screen = std::cell::Cell::new(next.keep_screen);
        let started = reopen(
            || {
                #[cfg(target_os = "macos")]
                let stamp = fixed::Stamp::read(&next.candidate)?;
                crate::fork_update::revalidate_for(&next.candidate, &version)?;
                let version =
                    codex_app_server_daemon::fork_release::executable_version(&next.candidate)?;
                #[cfg(target_os = "macos")]
                {
                    stamp.check(&next.candidate)?;
                    let _ = attempt.set((version.clone(), stamp));
                }
                Ok((version, launch(&next.candidate, &next, None, &screen)?))
            },
            || {
                if screen.replace(false) {
                    crate::tui::restore_restart_screen()?;
                }
                #[cfg(target_os = "macos")]
                if let Some((release, path)) = fixed::reopen_path(
                    &next.candidate,
                    &version,
                    attempt
                        .get()
                        .map(|(release, stamp)| (release.as_str(), *stamp)),
                    || rejected_config(&next.candidate, &next).is_some(),
                )? {
                    restored.set(true);
                    let failed = (path != next.candidate).then_some(next.candidate.as_path());
                    return Ok((release, launch(&path, &next, failed, &screen)?));
                }
                Ok((
                    version.clone(),
                    launch(&previous, &next, Some(&next.candidate), &screen)?,
                ))
            },
        );
        let (mut child, socket) = match started {
            Ok(Reopened::Candidate((new_version, started))) => {
                #[cfg(unix)]
                {
                let error = replace_launcher(&next.candidate, &started.0, &started.1);
                // Do not kill the working terminal if exec fails.
                tracing::error!(%error, "The launcher could not replace its executable");
                }
                previous = next.candidate.clone();
                version = new_version;
                started
            }
            Ok(Reopened::Previous((release, started), error)) => {
                version = release;
                tracing::warn!(%error, "The replacement CLI failed to start. Reopened the previous CLI.");
                // A project configuration can reject a valid release. Leave it selected elsewhere.
                if !restored.get()
                    && rejected_config(&next.candidate, &next).is_none()
                    && let Err(rollback) = crate::fork_update::rollback(&previous, &next.candidate)
                {
                    tracing::error!(%rollback, "Could not select the previous CLI for future launches");
                }
                started
            }
            Err(failures) => {
                let explain = |cli: &Path, error: anyhow::Error| {
                    let version = codex_app_server_daemon::fork_release::executable_version(cli)
                        .unwrap_or_else(|_| cli.display().to_string());
                    match rejected_config(cli, &next) {
                        Some(rejected) => rejected.to_string(),
                        None => format!("Codex {version} did not start. {error:#}"),
                    }
                };
                anyhow::bail!(
                    "Codex could not reopen this chat after an update.\n\n{}\n{}\n\nFix the problem, then run `codex resume {}`.",
                    explain(&next.candidate, failures.candidate),
                    explain(&previous, failures.previous),
                    next.thread
                );
            }
        };
        drop(next);
        // Wait for either a normal terminal exit or the next upgrade request.
        let incoming = read_frame(&socket);
        next = next_request(incoming, child.wait()?)?;
    }
}

#[cfg(unix)]
fn open_inherited_channel() -> Result<Option<Channel>> {
    let Some(value) = std::env::var_os(CHANNEL) else {
        return Ok(None);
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
    Ok(Some(socket))
}

#[cfg(windows)]
fn open_inherited_channel() -> Result<Option<Channel>> {
    let Some(addr) = std::env::var_os(CHANNEL_ADDR) else {
        return Ok(None);
    };
    let token = std::env::var_os(CHANNEL_TOKEN).context("Missing CLI restart token")?;
    // SAFETY: main initializes the channel before spawning threads or helpers.
    unsafe {
        std::env::remove_var(CHANNEL_ADDR);
        std::env::remove_var(CHANNEL_TOKEN);
    }
    let addr = addr.to_str().context("Invalid CLI restart address")?;
    let token = token.to_str().context("Invalid CLI restart token")?;
    let mut socket = TcpStream::connect(addr).context("Cannot connect to the CLI launcher")?;
    socket.set_write_timeout(Some(START_TIMEOUT))?;
    socket.write_all(token.as_bytes())?;
    Ok(Some(socket))
}
