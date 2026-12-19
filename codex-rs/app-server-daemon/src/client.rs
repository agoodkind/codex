use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use anyhow::Result;
use anyhow::anyhow;
use codex_app_server_protocol::ClientInfo;
use codex_app_server_protocol::InitializeCapabilities;
use codex_app_server_protocol::InitializeParams;
use codex_app_server_protocol::InitializeResponse;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCNotification;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::RequestId;
use codex_uds::UnixStream;
use futures::SinkExt;
use futures::StreamExt;
use tokio::io::AsyncRead;
use tokio::io::AsyncWrite;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::Message;

pub(crate) const CONTROL_SOCKET_RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);
const CLIENT_NAME: &str = "codex_app_server_daemon";
const INITIALIZE_REQUEST_ID: RequestId = RequestId::Integer(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProbeInfo {
    pub(crate) app_server_version: String,
}

pub(crate) async fn probe(socket_path: &Path) -> Result<ProbeInfo> {
    timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, probe_inner(socket_path))
        .await
        .with_context(|| {
            format!(
                "timed out probing app-server control socket {}",
                socket_path.display()
            )
        })?
}

async fn probe_inner(socket_path: &Path) -> Result<ProbeInfo> {
    let mut websocket = connect(socket_path).await?;

    let initialize_response = initialize(&mut websocket, /*experimental_api*/ false).await?;
    let initialized = JSONRPCMessage::Notification(JSONRPCNotification {
        method: "initialized".to_string(),
        params: None,
    });
    send_message(&mut websocket, &initialized)
        .await
        .context("failed to send initialized notification")?;
    websocket.close(None).await.ok();

    Ok(ProbeInfo {
        app_server_version: parse_version_from_user_agent(&initialize_response.user_agent)?,
    })
}

pub(crate) async fn connect(socket_path: &Path) -> Result<WebSocketStream<UnixStream>> {
    connect_at(socket_path, "ws://localhost/").await
}

async fn connect_at(socket_path: &Path, url: &str) -> Result<WebSocketStream<UnixStream>> {
    let stream = UnixStream::connect(socket_path)
        .await
        .with_context(|| format!("failed to connect to {}", socket_path.display()))?;
    let (websocket, _response) = client_async(url, stream)
        .await
        .with_context(|| format!("failed to upgrade {}", socket_path.display()))?;
    Ok(websocket)
}

// [ag] Dropping the connection before confirmation cancels the update pause.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) struct UpdateRequest(WebSocketStream<UnixStream>);

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl UpdateRequest {
    // [ag] The first reply acknowledges a control request. Active turns can
    // take any amount of time after the daemon starts routing new work.
    async fn begin(socket_path: &Path, command: String) -> Result<(Self, String)> {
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

    async fn read_reply(&mut self) -> Result<String> {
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

#[cfg(windows)]
pub(crate) async fn request_shutdown(socket_path: &Path, pid: u32) -> Result<()> {
    timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, async {
        let mut websocket = connect_at(socket_path, "ws://localhost/daemon/shutdown").await?;
        websocket
            .send(Message::Text(pid.to_string().into()))
            .await?;
        let reply = websocket
            .next()
            .await
            .context("shutdown socket closed without acknowledgment")??;
        anyhow::ensure!(
            matches!(reply, Message::Text(ack) if ack == pid.to_string()),
            "shutdown acknowledgment did not match the managed process {pid}"
        );
        websocket.close(None).await?;
        Ok(())
    })
    .await
    .context("timed out waiting for managed app-server shutdown acknowledgment")?
}

pub(crate) async fn initialize<S>(
    websocket: &mut WebSocketStream<S>,
    experimental_api: bool,
) -> Result<InitializeResponse>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let initialize = JSONRPCMessage::Request(JSONRPCRequest {
        id: INITIALIZE_REQUEST_ID,
        method: "initialize".to_string(),
        params: Some(serde_json::to_value(InitializeParams {
            client_info: ClientInfo {
                name: CLIENT_NAME.to_string(),
                title: Some("Codex App Server Daemon".to_string()),
                version: codex_build_info::runtime_version().to_string(),
            },
            capabilities: if experimental_api {
                Some(InitializeCapabilities {
                    experimental_api: true,
                    ..Default::default()
                })
            } else {
                None
            },
        })?),
        trace: None,
    });
    send_message(websocket, &initialize)
        .await
        .context("failed to send initialize request")?;

    let response = loop {
        let message = timeout(CONTROL_SOCKET_RESPONSE_TIMEOUT, read_message(websocket))
            .await
            .context("timed out waiting for initialize response")??;
        if let JSONRPCMessage::Response(response) = message
            && response.id == INITIALIZE_REQUEST_ID
        {
            break response;
        }
    };
    serde_json::from_value::<InitializeResponse>(response.result)
        .context("failed to parse initialize response")
}

pub(crate) async fn send_message<S>(
    websocket: &mut WebSocketStream<S>,
    message: &JSONRPCMessage,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    websocket
        .send(Message::Text(serde_json::to_string(message)?.into()))
        .await?;
    Ok(())
}

pub(crate) async fn read_message<S>(websocket: &mut WebSocketStream<S>) -> Result<JSONRPCMessage>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let frame = websocket
            .next()
            .await
            .ok_or_else(|| anyhow!("app-server closed the control socket"))??;
        let Message::Text(payload) = frame else {
            continue;
        };
        return serde_json::from_str::<JSONRPCMessage>(&payload)
            .context("failed to parse app-server JSON-RPC message");
    }
}

fn parse_version_from_user_agent(user_agent: &str) -> Result<String> {
    let (_originator, rest) = user_agent
        .split_once('/')
        .ok_or_else(|| anyhow!("app-server user-agent omitted version separator"))?;
    let version = rest
        .split_whitespace()
        .next()
        .filter(|version| !version.is_empty())
        .ok_or_else(|| anyhow!("app-server user-agent omitted version"))?;
    Ok(version.to_string())
}

#[cfg(all(test, unix))]
mod tests {
    use pretty_assertions::assert_eq;

    use super::parse_version_from_user_agent;

    async fn control_socket(
        home: &std::path::Path,
    ) -> (
        std::path::PathBuf,
        tokio::sync::mpsc::Receiver<codex_app_server_transport::TransportEvent>,
        tokio::task::JoinHandle<()>,
    ) {
        use codex_app_server_transport as transport;
        let socket = transport::app_server_control_socket_path(home).unwrap();
        let (tx, events) = tokio::sync::mpsc::channel(1);
        let acceptor = transport::start_control_socket_acceptor(
            socket.clone(),
            tx,
            Default::default(),
            transport::DaemonShutdownAccess::IdleOnly,
            transport::WebSocketCompression::Plain,
        )
        .await
        .unwrap();
        (socket.as_path().to_owned(), events, acceptor)
    }

    // [ag] Check that both the server and updater agree to restart.
    #[tokio::test]
    async fn ag_idle_restart_requires_server_and_updater_agreement() {
        use codex_app_server_transport as transport;
        let home = tempfile::tempdir().unwrap();
        let (socket, mut events, acceptor) = control_socket(home.path()).await;
        for idle in [false, true] {
            let answer = async {
                let Some(transport::TransportEvent::DaemonShutdownIfIdle {
                    reply,
                    acknowledged,
                }) = events.recv().await
                else {
                    panic!("expected an idle shutdown request");
                };
                reply.send(idle).unwrap();
                acknowledged.await.is_ok()
            };
            let (result, confirmed) = tokio::join!(
                super::request_idle_shutdown(socket.as_path(), std::process::id()),
                answer
            );
            assert_eq!((result.unwrap(), confirmed), (idle, idle));
        }
        acceptor.abort();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn ag_update_requires_confirmation_after_active_turns_finish() {
        use codex_app_server_transport::TransportEvent;
        let home = tempfile::tempdir().unwrap();
        let (socket, mut events, acceptor) = control_socket(home.path()).await;
        let pid = std::process::id();
        let canceled = async {
            let Some(TransportEvent::DaemonUpdate {
                ready,
                acknowledged,
            }) = events.recv().await
            else {
                panic!("Expected a scheduled update");
            };
            drop(acknowledged);
            ready.send(()).unwrap();
        };
        let confirm_canceled = async {
            let request = super::wait_for_update(socket.as_path(), pid).await.unwrap();
            assert!(request.confirm().await.is_err());
        };
        tokio::join!(canceled, confirm_canceled);
        for confirm in [false, true] {
            let server = async {
                let Some(TransportEvent::DaemonUpdate {
                    ready,
                    acknowledged,
                }) = events.recv().await
                else {
                    panic!("Expected a scheduled update");
                };
                ready.send(()).unwrap();
                acknowledged.await.is_ok()
            };
            let updater = async {
                let request = super::wait_for_update(socket.as_path(), pid).await.unwrap();
                if confirm {
                    request.confirm().await.unwrap();
                }
            };
            let (confirmed, ()) = tokio::join!(server, updater);
            assert_eq!(confirmed, confirm);
        }
        let mut waiting = Box::pin(super::wait_for_update(socket.as_path(), pid));
        let event = tokio::select! {
            _ = &mut waiting => panic!("The server still has active turns"),
            event = events.recv() => event,
        };
        let Some(TransportEvent::DaemonUpdate {
            ready,
            acknowledged,
        }) = event
        else {
            panic!("Expected a scheduled update");
        };
        drop(waiting);
        assert!(acknowledged.await.is_err());
        assert!(ready.send(()).is_err());
        acceptor.abort();
    }

    // [ag] Only an idle daemon can authorize an immediate restart.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn ag_prepares_idle_restart_and_leaves_busy_server_running() {
        use codex_app_server_transport::TransportEvent;
        let home = tempfile::tempdir().unwrap();
        let (socket, mut events, acceptor) = control_socket(home.path()).await;
        for available in [false, true] {
            let server = async {
                let Some(TransportEvent::PrepareUpdate { idle, confirm }) = events.recv().await
                else {
                    panic!("Expected a request for daemon availability");
                };
                idle.send(available).unwrap();
                confirm.await.is_ok()
            };
            let updater = async {
                let request = super::UpdateRequest::prepare(&socket, std::process::id())
                    .await
                    .unwrap();
                assert_eq!(request.is_some(), available);
                if let Some(request) = request {
                    request.confirm().await.unwrap();
                }
            };
            let (confirmed, ()) = tokio::join!(server, updater);
            assert_eq!(confirmed, available);
        }
        acceptor.abort();
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn ag_reverse_handoff_requires_explicit_release() {
        use codex_app_server_transport::TransportEvent;
        let home = tempfile::tempdir().unwrap();
        let (socket, mut events, acceptor) = control_socket(home.path()).await;
        for (response, expected) in [
            ("busy", Some(false)),
            ("failed", None),
            ("reverted", Some(true)),
        ] {
            let server = async {
                let Some(TransportEvent::Successor { command, reply }) = events.recv().await else {
                    panic!("Expected a reverse handoff request");
                };
                assert_eq!(command, "transfer:revert");
                reply.send(response.to_owned()).unwrap();
            };
            let ((), result) = tokio::join!(server, super::UpdateRequest::revert(&socket));
            assert_eq!(result.ok(), expected);
        }
        acceptor.abort();
    }

    // [ag] A lost updater cancels a handoff even while the server still owns active turns.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[tokio::test]
    async fn ag_handoff_requires_release_and_confirmation_before_promotion() {
        use codex_app_server_transport::TransportEvent;
        let home = tempfile::tempdir().unwrap();
        let (socket, mut events, acceptor) = control_socket(home.path()).await;
        let pid = std::process::id();
        let target = "0.177.4+ag.10";
        for cancel in [true, false] {
            let mut waiting = Box::pin(super::UpdateRequest::handoff(&socket, pid, target));
            let event = tokio::select! {
                _ = &mut waiting => panic!("The server still owns active turns"),
                event = events.recv() => event,
            };
            let Some(TransportEvent::Handoff {
                version,
                started,
                ready,
                confirm,
            }) = event
            else {
                panic!("Expected a handoff request");
            };
            assert_eq!(version, target);
            started.send(()).unwrap();
            if cancel {
                drop(waiting);
                assert!(confirm.await.is_err());
                continue;
            }
            ready.send(()).unwrap();
            waiting.await.unwrap().confirm().await.unwrap();
            confirm.await.unwrap();
        }
        let promote = async {
            let Some(TransportEvent::Successor { command, reply }) = events.recv().await else {
                panic!("Expected a promotion request");
            };
            assert_eq!(command, format!("promote:{pid}"));
            reply.send("promoted".to_string()).unwrap();
        };
        let ((), result) = tokio::join!(promote, super::UpdateRequest::promote(&socket, pid));
        result.unwrap();
        acceptor.abort();
    }

    #[test]
    fn parses_version_from_codex_user_agent() {
        assert_eq!(
            parse_version_from_user_agent(
                "codex_app_server_daemon/1.2.3 (Linux 6.8.0; x86_64) codex_cli_rs/1.2.3",
            )
            .expect("version"),
            "1.2.3"
        );
    }

    #[test]
    fn rejects_user_agent_without_version() {
        assert!(parse_version_from_user_agent("codex_app_server_daemon").is_err());
    }
}
