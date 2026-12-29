//! [ag] Fork additions to `unix_socket`.

use super::*;

// [ag] Only the local daemon can save a session before its first prompt.
#[cfg(any(unix, windows))]
pub async fn prepare_client_restart(
    home: &Path,
    id: codex_protocol::ThreadId,
    temporary: Option<uuid::Uuid>,
) -> IoResult<bool> {
    tokio::time::timeout(Duration::from_secs(2), async {
        let alias = crate::transport::app_server_control_socket_path(home)?;
        let socket = verified_local_daemon_socket(alias.as_path())?
            .ok_or_else(|| std::io::Error::other("Cannot verify the local daemon"))?;
        let stream = UnixStream::connect(socket.as_path()).await?;
        stream.ensure_same_user()?;
        let (mut ws, _) = tokio_tungstenite::client_async("ws://localhost/daemon/shutdown", stream)
            .await
            .map_err(std::io::Error::other)?;
        let request = match temporary {
            None => format!("save-chat:{id}"),
            Some(ticket) => format!("save-chat:{id}:{ticket}"),
        };
        ws.send(Message::Text(request.into()))
            .await
            .map_err(std::io::Error::other)?;
        Ok(matches!(ws.next().await,Some(Ok(Message::Text(value))) if value=="saved"))
    })
    .await
    .map_err(|_| {
        std::io::Error::new(
            ErrorKind::TimedOut,
            "The daemon did not confirm that it saved this chat",
        )
    })?
}
