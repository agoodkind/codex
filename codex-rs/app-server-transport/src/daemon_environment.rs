//! [ag] Exchange one environment on a verified local socket, outside WebSocket logging.

use crate::DaemonShutdownAccess;
use crate::app_server_control_socket_path;
use crate::verified_local_daemon_socket;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use codex_uds::UnixStream;
use std::collections::HashMap;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::sync::RwLock;
use tokio::time::timeout;

// A WebSocket upgrade starts with GET. Older servers reject this preamble
// before Codex sends any values.
const REQUEST: &[u8] = b"\0codex/daemon/environment/v1\r\n\r\n";
const READY: &[u8] = b"environment/v1";
const TURN_REQUEST: &[u8; REQUEST.len()] = b"\0codex/daemon/environment/v2\r\n\r\n";
const TURN_READY: &[u8; READY.len()] = b"environment/v2";
const APPLIED: u8 = 1;
const DEADLINE: Duration = Duration::from_secs(2);
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// Return false when a server lacks support for private environment updates.
pub async fn sync_launch_environment(
    codex_home: &Path,
    endpoint: &Path,
    vars: &HashMap<String, String>,
) -> io::Result<bool> {
    let alias = app_server_control_socket_path(codex_home)?;
    let Some(physical) = verified_local_daemon_socket(alias.as_path())? else {
        return Ok(false);
    };
    if endpoint != alias.as_path() && endpoint != physical.as_path() {
        return Ok(false);
    }

    exchange(physical.as_path(), vars).await
}

// [ag] Keep the initial snapshot and later publications in the same order on both servers.
static SUCCESSOR: RwLock<Weak<PathBuf>> = RwLock::const_new(Weak::new());

/// [ag] Keep both servers on the same exports between a safe turn boundary and resume.
#[must_use]
pub async fn pin_launch_environment() -> impl Send + Sync {
    SUCCESSOR.read().await
}

/// Forward new launches until the handoff finishes or rolls back.
#[must_use]
pub struct LaunchEnvironmentMirror {
    _socket: Arc<PathBuf>,
}

/// Copy the daemon's latest shell exports before the successor accepts work.
pub async fn mirror_launch_environment(socket: &Path) -> io::Result<LaunchEnvironmentMirror> {
    start_mirror(&SUCCESSOR, socket, EnvironmentSnapshot::managed_current).await
}

async fn start_mirror(
    successor: &RwLock<Weak<PathBuf>>,
    socket: &Path,
    current: impl FnOnce() -> Option<EnvironmentSnapshot>,
) -> io::Result<LaunchEnvironmentMirror> {
    let mut active = successor.write().await;
    if active.upgrade().is_some() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            "Codex is already synchronizing a successor.",
        ));
    }
    let snapshot = current()
        .ok_or_else(|| io::Error::other("The daemon has not received a launch environment."))?;
    forward(socket, snapshot.vars()).await?;
    let socket = Arc::new(socket.to_path_buf());
    *active = Arc::downgrade(&socket);
    Ok(LaunchEnvironmentMirror { _socket: socket })
}

async fn forward(socket: &Path, vars: &HashMap<String, String>) -> io::Result<()> {
    let physical = verified_local_daemon_socket(socket)?.ok_or_else(|| {
        io::Error::new(
            ErrorKind::PermissionDenied,
            "Codex could not verify the successor socket.",
        )
    })?;
    if !exchange(physical.as_path(), vars).await? {
        return Err(io::Error::new(
            ErrorKind::Unsupported,
            "The successor cannot synchronize terminal exports.",
        ));
    }
    Ok(())
}

// [ag] A transfer ID refers to one in-memory snapshot. Do not publish a
// running turn's variables as the defaults for other chats.
static TURNS: std::sync::LazyLock<std::sync::Mutex<HashMap<uuid::Uuid, Vec<u8>>>> =
    std::sync::LazyLock::new(Default::default);

pub async fn send_turn_snapshot(socket: &Path, id: uuid::Uuid, payload: &[u8]) -> io::Result<()> {
    let path = verified_local_daemon_socket(socket)?.ok_or(ErrorKind::PermissionDenied)?;
    if !exchange_snapshot(path.as_path(), payload, Some(id)).await? {
        return Err(ErrorKind::Unsupported.into());
    }
    Ok(())
}

pub fn take_turn_snapshot(id: uuid::Uuid) -> io::Result<Vec<u8>> {
    TURNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id)
        .ok_or_else(|| io::Error::other("Missing private snapshot for a migrating turn"))
}

async fn exchange(physical: &Path, vars: &HashMap<String, String>) -> io::Result<bool> {
    let payload = serde_json::to_vec(vars)
        .map_err(|_| io::Error::other("Codex could not encode terminal exports."))?;
    exchange_snapshot(physical, &payload, None).await
}

async fn exchange_snapshot(
    physical: &Path,
    payload: &[u8],
    turn: Option<uuid::Uuid>,
) -> io::Result<bool> {
    timeout(DEADLINE, async {
        let mut stream = UnixStream::connect(physical).await?;
        stream.ensure_same_user()?;
        let (request, ready): (&[u8], &[u8]) = if turn.is_some() {
            (TURN_REQUEST, TURN_READY)
        } else {
            (REQUEST, READY)
        };
        stream.write_all(request).await?;
        let mut response = [0; READY.len()];
        match stream.read_exact(&mut response).await {
            Ok(_) if response == ready => {}
            Ok(_) => return Ok(false),
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset
                ) =>
            {
                return Ok(false);
            }
            Err(error) => return Err(error),
        }

        if payload.len() > MAX_BYTES {
            return Err(io::Error::other("Terminal exports exceed 16 MiB."));
        }
        if let Some(turn) = turn {
            stream.write_all(turn.as_bytes()).await?;
        }
        stream.write_u32(payload.len() as u32).await?;
        stream.write_all(payload).await?;
        if stream.read_u8().await? != APPLIED {
            return Err(io::Error::other("Codex rejected these terminal exports."));
        }
        Ok(true)
    })
    .await
    .map_err(|_| {
        io::Error::new(
            ErrorKind::TimedOut,
            "Codex timed out waiting for confirmation from its background server.",
        )
    })?
}

// Leave HTTP request bytes available for WebSocket upgrades.
pub(crate) async fn handle_request(
    stream: &mut BufReader<UnixStream>,
    access: DaemonShutdownAccess,
    publish: impl FnOnce(HashMap<String, String>) -> u64,
) -> bool {
    match stream.fill_buf().await {
        Ok(bytes) if bytes.first() == REQUEST.first() => {}
        _ => return false,
    }
    if matches!(
        access,
        DaemonShutdownAccess::EnvironmentOnly | DaemonShutdownAccess::IdleOnly
    ) && stream.get_ref().ensure_same_user().is_ok()
    {
        match timeout(DEADLINE, receive(stream, publish)).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(kind = ?error.kind(), "Codex could not synchronize terminal exports")
            }
            Err(_) => tracing::warn!("Codex timed out waiting for terminal exports"),
        }
    }
    true
}

async fn receive(
    stream: &mut BufReader<UnixStream>,
    publish: impl FnOnce(HashMap<String, String>) -> u64,
) -> io::Result<()> {
    let mut request = [0; REQUEST.len()];
    stream.read_exact(&mut request).await?;
    let turn = if request == *TURN_REQUEST {
        stream.write_all(TURN_READY).await?;
        let mut id = [0; 16];
        stream.read_exact(&mut id).await?;
        Some(uuid::Uuid::from_bytes(id))
    } else if request == REQUEST {
        stream.write_all(READY).await?;
        None
    } else {
        return Err(ErrorKind::InvalidData.into());
    };
    let size = stream.read_u32().await? as usize;
    if size > MAX_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; size];
    stream.read_exact(&mut payload).await?;
    if let Some(id) = turn {
        let mut turns = TURNS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if turns.contains_key(&id) {
            return Err(ErrorKind::AlreadyExists.into());
        }
        turns.insert(id, payload);
        // Release abandoned snapshots if the sender disconnects before Load.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let _ = take_turn_snapshot(id);
        });
    } else {
        let vars: HashMap<String, String> =
            serde_json::from_slice(&payload).map_err(|_| ErrorKind::InvalidData)?;
        if vars
            .iter()
            .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
        {
            return Err(ErrorKind::InvalidData.into());
        }
        publish_launch(&SUCCESSOR, vars, publish).await?;
    }
    stream.write_u8(APPLIED).await
}

// [ag] A new launch may use either server immediately after it receives confirmation.
async fn publish_launch(
    successor: &RwLock<Weak<PathBuf>>,
    vars: HashMap<String, String>,
    publish: impl FnOnce(HashMap<String, String>) -> u64,
) -> io::Result<()> {
    let active = successor.write().await;
    if let Some(socket) = active.upgrade() {
        forward(&socket, &vars).await?;
    }
    publish(vars);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bind_private_daemon_socket;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn ag_live_snapshot_is_private_and_single_use() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let socket = home.path().join("successor.sock");
        let (mut listener, _guard) = bind_private_daemon_socket(&socket).await?;
        let id = uuid::Uuid::now_v7();
        let snapshot = b"unread command result";
        let receiver = async {
            let mut stream = BufReader::new(listener.accept().await?);
            assert!(
                handle_request(&mut stream, DaemonShutdownAccess::IdleOnly, |_| {
                    panic!("a turn snapshot must not replace global exports")
                })
                .await
            );
            Ok::<_, io::Error>(())
        };
        tokio::try_join!(receiver, send_turn_snapshot(&socket, id, snapshot))?;
        assert_eq!(take_turn_snapshot(id)?, snapshot);
        assert!(take_turn_snapshot(id).is_err());
        Ok(())
    }

    // [ag] The successor receives the last launch first, then complete replacements.
    #[tokio::test]
    async fn ag_handoff_mirrors_launches_only_until_the_guard_drops() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let socket = home.path().join("successor.sock");
        let (mut listener, _guard) = bind_private_daemon_socket(&socket).await?;
        let active = RwLock::new(Weak::new());
        let initial = HashMap::from([("EDITOR".to_owned(), "first".to_owned())]);
        let next = HashMap::from([("PATH".to_owned(), "/latest".to_owned())]);
        let successor = async {
            let mut received = Vec::new();
            for _ in 0..2 {
                let mut stream = BufReader::new(listener.accept().await?);
                assert!(
                    handle_request(&mut stream, DaemonShutdownAccess::IdleOnly, |vars| {
                        received.push(vars);
                        1
                    })
                    .await
                );
            }
            Ok::<_, io::Error>(received)
        };
        let predecessor = async {
            let mirror = start_mirror(&active, &socket, || {
                Some(EnvironmentSnapshot::from_vars(initial.clone()))
            })
            .await?;
            let mut applied = Vec::new();
            let mut publish = |vars| {
                applied.push(vars);
                1
            };
            publish_launch(&active, next.clone(), &mut publish).await?;
            drop(mirror);
            publish_launch(&active, HashMap::new(), publish).await?;
            assert_eq!(applied, [next.clone(), HashMap::new()]);
            Ok::<_, io::Error>(())
        };
        let (received, ()) = tokio::try_join!(successor, predecessor)?;
        assert_eq!(received, [initial, next]);
        Ok(())
    }

    #[tokio::test]
    async fn ag_resume_keeps_the_turn_environment_until_adoption() -> io::Result<()> {
        let pin = pin_launch_environment().await;
        let published = std::cell::Cell::new(false);
        let launch = publish_launch(&SUCCESSOR, HashMap::new(), |_| {
            published.set(true);
            1
        });
        tokio::pin!(launch);
        assert!(futures::poll!(&mut launch).is_pending());
        assert!(!published.get());
        drop(pin);
        launch.await?;
        assert!(published.get());
        Ok(())
    }

    #[tokio::test]
    async fn ag_handoff_rejects_an_unverified_successor() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let socket = home.path().join("successor.sock");
        let active = RwLock::new(Weak::new());
        let result = start_mirror(&active, &socket, || {
            Some(EnvironmentSnapshot::from_vars(HashMap::new()))
        })
        .await;
        assert!(matches!(result, Err(error) if error.kind() == ErrorKind::PermissionDenied));
        assert!(active.read().await.upgrade().is_none());
        Ok(())
    }

    #[tokio::test]
    async fn ag_unverified_socket_cannot_receive_terminal_exports() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let alias = app_server_control_socket_path(home.path())?;
        let vars = HashMap::from([("EDITOR".to_owned(), "editor".to_owned())]);
        let unrelated = home.path().join("another.sock");
        std::fs::create_dir_all(alias.parent().unwrap())?;
        std::os::unix::fs::symlink(&unrelated, alias.as_path())?;
        assert!(!sync_launch_environment(home.path(), alias.as_path(), &vars).await?);
        std::fs::remove_file(alias.as_path())?;
        let (_listener, _guard) = bind_private_daemon_socket(alias.as_path()).await?;
        assert!(!sync_launch_environment(home.path(), &unrelated, &vars).await?);
        Ok(())
    }

    #[tokio::test]
    async fn ag_only_managed_sockets_accept_terminal_exports() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let alias = app_server_control_socket_path(home.path())?;
        let (mut listener, _guard) = bind_private_daemon_socket(alias.as_path()).await?;
        let vars = HashMap::from([("EDITOR".to_owned(), "editor with spaces".to_owned())]);
        for access in [
            DaemonShutdownAccess::Disabled,
            DaemonShutdownAccess::IdleOnly,
            DaemonShutdownAccess::EnvironmentOnly,
        ] {
            let mut applied = None;
            let server = async {
                let mut stream = BufReader::new(listener.accept().await?);
                assert!(
                    handle_request(&mut stream, access, |received| {
                        applied = Some(received);
                        1
                    })
                    .await
                );
                Ok::<_, io::Error>(())
            };
            let client = sync_launch_environment(home.path(), alias.as_path(), &vars);
            let (result, synced) = tokio::join!(server, client);
            result?;
            let supported = !matches!(access, DaemonShutdownAccess::Disabled);
            assert_eq!(synced?, supported);
            assert_eq!(applied.as_ref(), supported.then_some(&vars));
        }
        Ok(())
    }

    #[tokio::test]
    async fn ag_legacy_daemon_receives_only_the_capability_request() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let alias = app_server_control_socket_path(home.path())?;
        let (mut listener, _guard) = bind_private_daemon_socket(alias.as_path()).await?;
        let vars = HashMap::from([("EDITOR".to_owned(), "editor".to_owned())]);
        let legacy = async {
            let mut stream = listener.accept().await?;
            stream.shutdown().await?;
            let mut received = Vec::new();
            stream.read_to_end(&mut received).await?;
            Ok::<_, io::Error>(received)
        };
        let client = sync_launch_environment(home.path(), alias.as_path(), &vars);
        let (received, synced) = tokio::join!(legacy, client);
        assert!(!synced?);
        assert_eq!(received?, REQUEST);
        Ok(())
    }
}
