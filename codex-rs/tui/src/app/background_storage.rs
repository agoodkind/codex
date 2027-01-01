//! [ag] Store background suggestions and title history by server and thread.
use crate::AppServerTarget;
use codex_app_server_client::RemoteAppServerEndpoint;
use codex_protocol::ThreadId;
use sha2::Digest;
use sha2::Sha256;
use std::io;
use std::path::Path;
use std::path::PathBuf;

pub(in crate::app) fn path(
    home: &Path,
    scope: &str,
    target: &AppServerTarget,
    thread: ThreadId,
) -> PathBuf {
    home.join(scope)
        .join(namespace(target))
        .join(format!("{thread}.json"))
}

// BackendId changes on restart. Local daemon and embedded clients share saved threads.
fn namespace(target: &AppServerTarget) -> String {
    match target {
        AppServerTarget::Embedded | AppServerTarget::LocalDaemon { .. } => "local".into(),
        AppServerTarget::Cloud => "cloud".into(),
        AppServerTarget::Remote { endpoint } => {
            let address = match endpoint {
                RemoteAppServerEndpoint::WebSocket { websocket_url, .. } => {
                    websocket_url.as_bytes()
                }
                RemoteAppServerEndpoint::UnixSocket { socket_path } => {
                    socket_path.as_os_str().as_encoded_bytes()
                }
            };
            format!("remote-{:x}", Sha256::digest(address))
        }
    }
}

pub(in crate::app) async fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match tokio::fs::read(path).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(in crate::app) async fn write_async(path: PathBuf, bytes: Vec<u8>) -> io::Result<()> {
    tokio::task::spawn_blocking(move || write(&path, &bytes))
        .await
        .map_err(io::Error::other)?
}

pub(in crate::app) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing cache directory"))?;
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.persist(path)?;
    Ok(())
}
