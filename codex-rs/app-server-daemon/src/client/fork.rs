//! [ag] Fork additions to `client`.

use super::*;

// [ag] Dropping the connection before confirmation cancels the update pause.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) struct UpdateRequest(WebSocketStream<UnixStream>);

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) async fn wait_for_update(socket_path: &Path, pid: u32) -> Result<UpdateRequest> {
    let mut socket = timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, async {
        let mut socket = connect_at(socket_path, "ws://localhost/daemon/shutdown").await?;
        socket
            .send(Message::Text(format!("update:{pid}").into()))
            .await?;
        Ok::<_, anyhow::Error>(socket)
    })
    .await
    .context("Timed out requesting a scheduled daemon update")??;
    // Active turns and approvals can outlast a normal control request.
    match socket
        .next()
        .await
        .context("The daemon canceled the update")??
    {
        Message::Text(reply) if reply.as_str() == pid.to_string() => Ok(UpdateRequest(socket)),
        _ => anyhow::bail!("The daemon did not confirm PID {pid} for the update"),
    }
}

// [ag] A predecessor can finish rollback if the updater exits during migration.
#[cfg(any(target_os = "macos", target_os = "linux", all(test, unix)))]
pub(crate) async fn request_idle_shutdown(socket_path: &Path, pid: u32) -> Result<bool> {
    timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, async {
        let mut websocket = connect_at(socket_path, "ws://localhost/daemon/shutdown").await?;
        websocket
            .send(Message::Text(format!("idle:{pid}").into()))
            .await?;
        match websocket
            .next()
            .await
            .context("The daemon closed the idle restart request")??
        {
            Message::Text(text) if text == "busy" => Ok(false),
            Message::Text(text) if text.as_str() == pid.to_string() => {
                websocket.send(Message::Text("restart".into())).await?;
                Ok(true)
            }
            _ => anyhow::bail!("Unexpected response to the idle restart request for daemon {pid}"),
        }
    })
    .await
    .context("The daemon did not answer the idle restart request")?
}

impl UpdateRequest {
    // [ag] The first reply acknowledges a control request. Active turns can
    // take any amount of time after the daemon starts routing new work.
    pub(crate) async fn begin(socket_path: &Path, command: String) -> Result<(Self, String)> {
        timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, async {
            let mut socket = connect_at(socket_path, "ws://localhost/daemon/shutdown").await?;
            socket.send(Message::Text(command.into())).await?;
            let mut request = Self(socket);
            let reply = request.read_reply().await?;
            Ok((request, reply))
        })
        .await
        .context("Timed out waiting for the daemon to acknowledge the update request")?
    }

    // [ag] A reverse handoff can wait on an active approval. Only the connection
    // and request write have deadlines, as in a forward handoff.
    pub(crate) async fn revert(socket_path: &Path) -> Result<bool> {
        let mut request = timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, async {
            let mut socket = connect_at(socket_path, "ws://localhost/daemon/shutdown").await?;
            socket.send(Message::Text("transfer:revert".into())).await?;
            anyhow::Ok(Self(socket))
        })
        .await
        .context("The daemon did not accept a reverse handoff request")??;
        match request.read_reply().await?.as_str() {
            "reverted" => Ok(true),
            "busy" => Ok(false),
            _ => anyhow::bail!("The daemon could not restore all conversations"),
        }
    }

    pub(crate) async fn transfer_query(socket_path: &Path, query: &str) -> Result<String> {
        let (_, reply) = Self::begin(socket_path, format!("transfer:{query}")).await?;
        Ok(reply)
    }

    pub(crate) async fn read_reply(&mut self) -> Result<String> {
        match self
            .0
            .next()
            .await
            .context("The daemon closed the update connection")??
        {
            Message::Text(reply) => Ok(reply.to_string()),
            _ => anyhow::bail!("The daemon did not send an update response"),
        }
    }

    pub(crate) async fn prepare(socket_path: &Path, pid: u32) -> Result<Option<Self>> {
        let (request, reply) = Self::begin(socket_path, format!("prepare:{pid}")).await?;
        match reply.as_str() {
            "idle" => Ok(Some(request)),
            "busy" => Ok(None),
            _ => anyhow::bail!("The daemon did not report its availability for an update"),
        }
    }

    pub(crate) async fn handoff(socket_path: &Path, pid: u32, version: &str) -> Result<Self> {
        let (mut request, reply) =
            Self::begin(socket_path, format!("handoff:{pid}:{version}")).await?;
        anyhow::ensure!(
            reply == "routing",
            "The daemon refused to start the handoff"
        );
        anyhow::ensure!(
            request.read_reply().await? == "ready",
            "The daemon canceled the handoff"
        );
        Ok(request)
    }

    pub(crate) async fn promote(socket_path: &Path, pid: u32) -> Result<()> {
        let (_, reply) = Self::begin(socket_path, format!("promote:{pid}")).await?;
        anyhow::ensure!(
            reply == "promoted",
            "The successor did not accept the public socket"
        );
        Ok(())
    }

    pub(crate) async fn confirm(mut self) -> Result<()> {
        self.0.send(Message::Text("restart".into())).await?;
        anyhow::ensure!(
            self.read_reply().await? == "restarting",
            "The daemon did not confirm shutdown"
        );
        Ok(())
    }
}
