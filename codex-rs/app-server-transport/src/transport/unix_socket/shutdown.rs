use super::*;

pub(super) async fn run_daemon_shutdown<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut websocket: tokio_tungstenite::WebSocketStream<S>,
    transport_event_tx: mpsc::Sender<TransportEvent>,
    access: DaemonShutdownAccess,
) {
    let pid = std::process::id().to_string();
    let Some(Ok(Message::Text(request))) = websocket.next().await else {
        return;
    };
    if matches!(access, DaemonShutdownAccess::IdleOnly) {
        if let Some(value) = request.strip_prefix("save-chat:") {
            let (value, temporary) = match value.split_once(':') {
                None => (value, None),
                Some((id, token)) => {
                    let Ok(ticket) = uuid::Uuid::parse_str(token) else {
                        return;
                    };
                    (id, Some(ticket))
                }
            };
            let Ok(id) = codex_protocol::ThreadId::from_string(value) else {
                return;
            };
            let (ready, reply) = tokio::sync::oneshot::channel();
            if transport_event_tx
                .send(TransportEvent::PrepareClientRestart {
                    id,
                    temporary,
                    ready,
                })
                .await
                .is_ok()
            {
                let result = if matches!(reply.await, Ok(true)) {
                    "saved"
                } else {
                    "unavailable"
                };
                let _ = websocket.send(Message::Text(result.into())).await;
            }
            return;
        }
        let (confirm, confirmation) = tokio::sync::oneshot::channel();
        if request.as_str() == format!("prepare:{pid}") {
            let (idle, reply) = tokio::sync::oneshot::channel();
            if transport_event_tx
                .send(TransportEvent::PrepareUpdate {
                    idle,
                    confirm: confirmation,
                })
                .await
                .is_err()
            {
                return;
            }
            let Ok(idle) = reply.await else { return };
            let response = if idle { "idle" } else { "busy" };
            if websocket
                .send(Message::Text(response.into()))
                .await
                .is_err()
                || !idle
            {
                return;
            }
        } else if let Some(version) = request.strip_prefix(&format!("handoff:{pid}:")) {
            let (started, accepted) = tokio::sync::oneshot::channel();
            let (ready, drained) = tokio::sync::oneshot::channel();
            let event = TransportEvent::Handoff {
                version: version.to_string(),
                started,
                ready,
                confirm: confirmation,
            };
            if transport_event_tx.send(event).await.is_err()
                || accepted.await.is_err()
                || websocket
                    .send(Message::Text("routing".into()))
                    .await
                    .is_err()
            {
                return;
            }
            tokio::select! {
                _ = websocket.next() => return,
                result = drained => if result.is_err() { return },
            }
            if websocket.send(Message::Text("ready".into())).await.is_err() {
                return;
            }
        } else if request.as_str() == format!("promote:{pid}") || request.starts_with("transfer:") {
            let (reply, result) = tokio::sync::oneshot::channel();
            let event = TransportEvent::Successor {
                command: request.to_string(),
                reply,
            };
            if transport_event_tx.send(event).await.is_ok()
                && let Ok(response) = result.await
            {
                let _ = websocket.send(Message::Text(response.into())).await;
            }
            return;
        } else {
            return legacy_shutdown(
                websocket,
                transport_event_tx,
                access,
                pid,
                request.to_string(),
            )
            .await;
        }
        if matches!(tokio::time::timeout(Duration::from_secs(10), websocket.next()).await, Ok(Some(Ok(Message::Text(value)))) if value == "restart")
            && confirm.send(()).is_ok()
        {
            let _ = websocket.send(Message::Text("restarting".into())).await;
        }
        return;
    }
    legacy_shutdown(
        websocket,
        transport_event_tx,
        access,
        pid,
        request.to_string(),
    )
    .await;
}

async fn legacy_shutdown<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    mut websocket: tokio_tungstenite::WebSocketStream<S>,
    transport_event_tx: mpsc::Sender<TransportEvent>,
    access: DaemonShutdownAccess,
    pid: String,
    request: String,
) {
    if matches!(access, DaemonShutdownAccess::IdleOnly)
        && request.as_str() == format!("update:{pid}")
    {
        let (ready, drained) = tokio::sync::oneshot::channel();
        let (confirm, acknowledged) = tokio::sync::oneshot::channel();
        let event = TransportEvent::DaemonUpdate {
            ready,
            acknowledged,
        };
        if transport_event_tx.send(event).await.is_err() {
            return;
        }
        // A disconnect cancels the pause even if a turn still needs a reply.
        tokio::select! {
            _ = websocket.next() => return,
            result = drained => if result.is_err() { return },
        }
        if websocket.send(Message::Text(pid.into())).await.is_ok()
            && matches!(tokio::time::timeout(Duration::from_secs(10), websocket.next()).await, Ok(Some(Ok(Message::Text(value)))) if value == "restart")
            && confirm.send(()).is_ok()
        {
            if let Err(error) = websocket.send(Message::Text("restarting".into())).await {
                warn!(%error, "Cannot confirm the daemon restart to the updater");
            }
        }
        return;
    }
    // Older fork updaters only request a restart when the server is already idle.
    if matches!(access, DaemonShutdownAccess::IdleOnly) && request.as_str() == format!("idle:{pid}")
    {
        let (reply, accepted) = tokio::sync::oneshot::channel();
        let (sent, acknowledged) = tokio::sync::oneshot::channel();
        let event = TransportEvent::DaemonShutdownIfIdle {
            reply,
            acknowledged,
        };
        if transport_event_tx.send(event).await.is_ok()
            && let Ok(idle) = accepted.await
        {
            let response = if idle { pid } else { "busy".to_owned() };
            if websocket.send(Message::Text(response.into())).await.is_ok()
                && idle
                && matches!(tokio::time::timeout(Duration::from_secs(2), websocket.next()).await, Ok(Some(Ok(Message::Text(confirm)))) if confirm == "restart")
            {
                let _ = sent.send(());
            }
        }
        return;
    }
    if !matches!(access, DaemonShutdownAccess::Managed) || request != pid {
        return;
    }
    if websocket.send(Message::Text(pid.into())).await.is_err() {
        return;
    }
    // Let the manager receive the acknowledgment before the main loop closes connections.
    let _ = tokio::time::timeout(Duration::from_secs(2), websocket.next()).await;
    let _ = transport_event_tx
        .send(TransportEvent::DaemonShutdown)
        .await;
}
