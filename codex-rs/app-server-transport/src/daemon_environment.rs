//! [ag] Exchange one environment on a verified local socket, outside WebSocket logging.

use crate::DaemonShutdownAccess;
use crate::app_server_control_socket_path;
use crate::verified_local_daemon_socket;
use codex_uds::UnixStream;
use std::collections::HashMap;
use std::io;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::time::timeout;

// A WebSocket upgrade starts with GET. Older servers reject this preamble
// before the client sends any values.
const REQUEST: &[u8] = b"\0codex/daemon/environment/v1\r\n\r\n";
const READY: &[u8] = b"environment/v1";
const APPLIED: u8 = 1;
const DEADLINE: Duration = Duration::from_secs(2);
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// Returns false if the selected server does not support private environment updates.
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

    timeout(DEADLINE, async {
        let mut stream = UnixStream::connect(physical.as_path()).await?;
        stream.ensure_same_user()?;
        stream.write_all(REQUEST).await?;
        let mut response = [0; READY.len()];
        match stream.read_exact(&mut response).await {
            Ok(_) if response == READY => {}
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

        let payload = serde_json::to_vec(vars)
            .map_err(|_| io::Error::other("Could not encode the terminal environment."))?;
        if payload.len() > MAX_BYTES {
            return Err(io::Error::other("The terminal environment exceeds 16 MiB."));
        }
        stream.write_u32(payload.len() as u32).await?;
        stream.write_all(&payload).await?;
        if stream.read_u8().await? != APPLIED {
            return Err(io::Error::other(
                "The daemon rejected the terminal environment.",
            ));
        }
        Ok(true)
    })
    .await
    .map_err(|_| {
        io::Error::new(
            ErrorKind::TimedOut,
            "The daemon did not confirm the terminal environment in time.",
        )
    })?
}

// Leave the buffered HTTP request intact for the normal WebSocket handler.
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
                tracing::warn!(kind = ?error.kind(), "Could not synchronize the terminal environment")
            }
            Err(_) => tracing::warn!("Timed out receiving the terminal environment"),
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
    if request != REQUEST {
        return Err(ErrorKind::InvalidData.into());
    }
    stream.write_all(READY).await?;
    let size = stream.read_u32().await? as usize;
    if size > MAX_BYTES {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; size];
    stream.read_exact(&mut payload).await?;
    let vars: HashMap<String, String> =
        serde_json::from_slice(&payload).map_err(|_| ErrorKind::InvalidData)?;
    if vars
        .iter()
        .any(|(key, value)| key.is_empty() || key.contains(['=', '\0']) || value.contains('\0'))
    {
        return Err(ErrorKind::InvalidData.into());
    }
    publish(vars);
    stream.write_u8(APPLIED).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bind_private_daemon_socket;
    use pretty_assertions::assert_eq;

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
