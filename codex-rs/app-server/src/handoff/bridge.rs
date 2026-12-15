//! [ag] Each client keeps its initialization options and its own successor connection.

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCNotification;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_transport::CHANNEL_CAPACITY;
use codex_app_server_transport::OutgoingMessage;
use codex_app_server_transport::QueuedOutgoingMessage;
use codex_protocol::ThreadId;
use codex_uds::UnixStream;
use futures::SinkExt;
use futures::StreamExt;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::Message;

const IO_TIMEOUT: Duration = Duration::from_secs(10);
const RESUME_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_PREFIX: &str = "codex-successor:";

type Socket = WebSocketStream<UnixStream>;
type Completion = oneshot::Sender<Result<()>>;

#[derive(Clone)]
pub(super) struct Bridge(mpsc::Sender<Submission>, Subscriptions);

type Subscriptions = std::sync::Arc<std::sync::Mutex<HashSet<ThreadId>>>;

struct Submission {
    message: JSONRPCMessage,
    resume: Option<RequestId>,
    complete: Completion,
}

async fn open(path: &Path, url: &str) -> Result<Socket> {
    let stream = UnixStream::connect(path).await?;
    #[cfg(unix)]
    stream.ensure_same_user()?;
    #[cfg(windows)]
    stream.ensure_non_elevated_peer()?;
    let (socket, _) = client_async(url, stream).await?;
    Ok(socket)
}

async fn read(socket: &mut Socket) -> Result<String> {
    loop {
        match socket
            .next()
            .await
            .context("The successor disconnected")??
        {
            Message::Text(text) => return Ok(text.to_string()),
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => bail!("The successor closed the connection or sent an invalid message"),
        }
    }
}

// [ag] Ownership decisions can take longer than a connection timeout.
// Wait for the result or a disconnect before asking the other server to resume.
pub(super) async fn ownership(path: &Path, command: String) -> Result<String> {
    let mut socket = timeout(IO_TIMEOUT, async {
        let mut socket = open(path, "ws://localhost/daemon/shutdown").await?;
        socket.send(Message::Text(command.into())).await?;
        anyhow::Ok(socket)
    })
    .await
    .context("The successor did not accept the ownership query")??;
    read(&mut socket).await
}

// [ag] Capture the identity from the same socket that answers the version check.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) async fn verify(
    path: &Path,
    target: &str,
) -> Result<codex_app_server_daemon::SuccessorProcess> {
    timeout(IO_TIMEOUT, async {
        let mut socket = open(path, "ws://localhost/daemon/shutdown").await?;
        let process = codex_app_server_daemon::SuccessorProcess::capture(socket.get_ref()).await?;
        socket
            .send(Message::Text("transfer:version".into()))
            .await?;
        anyhow::ensure!(
            read(&mut socket).await? == target,
            "The successor did not confirm {target}"
        );
        Ok(process)
    })
    .await
    .context("The successor did not answer the version check")?
}

pub(super) async fn command(path: &Path, command: String) -> Result<String> {
    timeout(IO_TIMEOUT, async {
        let mut socket = open(path, "ws://localhost/daemon/shutdown").await?;
        socket.send(Message::Text(command.into())).await?;
        read(&mut socket).await
    })
    .await
    .context("The successor did not confirm the handoff command in time")?
}

async fn write(socket: &mut Socket, message: &JSONRPCMessage) -> Result<()> {
    let text = serde_json::to_string(message)?;
    timeout(IO_TIMEOUT, socket.send(Message::Text(text.into())))
        .await
        .context("The successor stopped accepting messages")??;
    Ok(())
}

pub(super) async fn connect(
    path: &Path,
    initialize: JSONRPCRequest,
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    routes: std::sync::Weak<tokio::sync::Mutex<super::Routes>>,
) -> Result<Bridge> {
    let socket = timeout(IO_TIMEOUT, async {
        let mut socket = open(path, "ws://localhost/").await?;
        let id = initialize.id.clone();
        write(&mut socket, &JSONRPCMessage::Request(initialize)).await?;
        loop {
            let message = serde_json::from_str(&read(&mut socket).await?)?;
            match message {
                JSONRPCMessage::Response(response) if response.id == id => break,
                JSONRPCMessage::Error(error) if error.id == id => bail!(
                    "The successor refused initialization: {}",
                    error.error.message
                ),
                other => forward(&writer, other).await?,
            }
        }
        write(
            &mut socket,
            &JSONRPCMessage::Notification(JSONRPCNotification {
                method: "initialized".to_string(),
                params: None,
            }),
        )
        .await?;
        anyhow::Ok(socket)
    })
    .await
    .context("The successor did not initialize in time")??;
    let (tx, rx) = mpsc::channel(CHANNEL_CAPACITY);
    let subscriptions = Subscriptions::default();
    let subscribed = subscriptions.clone();
    tokio::spawn(async move {
        if let Err(error) = relay(socket, writer, rx, subscribed, routes).await {
            tracing::warn!(%error, "The client lost its connection to the successor");
        }
    });
    Ok(Bridge(tx, subscriptions))
}

// The two servers can issue the same approval ID. Keep integer and string IDs distinct.
fn wrap(id: &RequestId) -> Result<RequestId> {
    Ok(RequestId::String(format!(
        "{REQUEST_PREFIX}{}",
        serde_json::to_string(id)?
    )))
}

fn unwrap_id(id: &RequestId) -> Option<RequestId> {
    let RequestId::String(id) = id else {
        return None;
    };
    serde_json::from_str(id.strip_prefix(REQUEST_PREFIX)?).ok()
}

pub(super) fn for_successor(message: &JSONRPCMessage) -> bool {
    match message {
        JSONRPCMessage::Response(response) => unwrap_id(&response.id).is_some(),
        JSONRPCMessage::Error(error) => unwrap_id(&error.id).is_some(),
        _ => false,
    }
}

async fn forward(
    writer: &mpsc::Sender<QueuedOutgoingMessage>,
    mut message: JSONRPCMessage,
) -> Result<()> {
    match &mut message {
        JSONRPCMessage::Request(request) => request.id = wrap(&request.id)?,
        JSONRPCMessage::Notification(notification)
            // The private daemon's drain only affects its own conversations.
            if matches!(notification.method.as_str(), "remoteControl/status/changed" | "daemon/update/status/changed") =>
        {
            return Ok(());
        }
        JSONRPCMessage::Notification(notification)
            if notification.method == "serverRequest/resolved" =>
        {
            let id = notification
                .params
                .as_mut()
                .and_then(|params| params.get_mut("requestId"))
                .context("The successor omitted the resolved request ID")?;
            *id = serde_json::to_value(wrap(&serde_json::from_value(id.clone())?)?)?;
        }
        _ => {}
    }
    let queued = QueuedOutgoingMessage::new(OutgoingMessage::Forwarded(Box::new(message)));
    timeout(IO_TIMEOUT, writer.send(queued))
        .await
        .context("The client stopped reading successor messages")?
        .map_err(|_| anyhow::anyhow!("The client disconnected"))
}

// A resume reply can arrive after another connection finished returning that chat.
fn classify_writer(
    routes: &super::Routes,
    id: ThreadId,
    error: &mut codex_app_server_protocol::JSONRPCErrorError,
) {
    let Some(epoch) = routes.recovery.epoch else {
        return;
    };
    let local = routes
        .local
        .as_ref()
        .is_some_and(|local| local.contains(&id));
    let changing = routes.transferring.contains_key(&id) || routes.recovery.loading(id);
    let classification = if changing {
        "transferring"
    } else if local {
        "returned"
    } else {
        "unverified"
    };
    let detected = local.then_some(epoch.source);
    tracing::warn!(thread_id = %id, expected_pid = epoch.target, detected_pid = ?detected,
        generation = epoch.generation, classification, "Writer conflict during daemon handoff");
    if local || changing {
        *error = crate::error_code::invalid_request("Codex is reconnecting to this conversation.");
        error.data = Some(serde_json::json!({"reason":"serverUpdating","threadId":id}));
    }
}

async fn relay(
    mut socket: Socket,
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    mut rx: mpsc::Receiver<Submission>,
    subscribed: Subscriptions,
    routes: std::sync::Weak<tokio::sync::Mutex<super::Routes>>,
) -> Result<()> {
    let mut resumes = HashMap::<RequestId, Completion>::new();
    let mut queued = HashSet::new();
    let mut subscriptions = HashMap::new();
    let mut opening = HashMap::new();
    let mut closing = None;
    loop {
        tokio::select! {
            _ = writer.closed() => return Ok(()),
            // [ag] An update can be canceled after the queue accepted a message.
            // Deliver the original receipt instead of resubmitting the request.
            () = async { if let Some(deadline) = closing { tokio::time::sleep_until(deadline).await } }, if closing.is_some() => {
                bail!("The successor did not confirm pending queue requests");
            }
            submission = rx.recv(), if closing.is_none() => {
                let Some(Submission { message, resume, complete }) = submission else {
                    if queued.is_empty() {
                        return Ok(());
                    }
                    closing = Some(tokio::time::Instant::now() + IO_TIMEOUT);
                    continue;
                };
                if complete.is_closed() {
                    continue;
                }
                // Keep canceled resume IDs until their replies arrive. Clients must never
                // receive responses to requests that the bridge made on their behalf.
                if resume.is_some() && resumes.len() >= CHANNEL_CAPACITY {
                    let _ = complete.send(Err(anyhow::anyhow!("Too many pending thread resumes")));
                    continue;
                }
                if let JSONRPCMessage::Request(request) = &message {
                    match request.method.as_str() {
                        "thread/start" | "thread/fork" | "thread/resume" => {
                            if request.method == "thread/resume" && let Some(id) = super::thread_id(request) {
                                opening.insert(request.id.clone(), id);
                            }
                            subscriptions.insert(request.id.clone(), None);
                        }
                        "thread/unsubscribe" => {
                            subscriptions.insert(request.id.clone(), super::thread_id(request));
                        }
                        method if method.starts_with("thread/queue/") => {
                            queued.insert(request.id.clone());
                        }
                        _ => {}
                    }
                }
                write(&mut socket, &message).await?;
                if let Some(id) = resume {
                    resumes.insert(id, complete);
                } else {
                    let _ = complete.send(Ok(()));
                }
            }
            result = read(&mut socket) => {
                let mut message = serde_json::from_str(&result?)?;
                match &mut message {
                    JSONRPCMessage::Response(reply) => { opening.remove(&reply.id); }
                    JSONRPCMessage::Error(reply) => {
                        if let Some(thread) = opening.remove(&reply.id)
                            && reply.error.message.contains("already has an active writer")
                            && let Some(routes) = routes.upgrade() {
                            classify_writer(&*routes.lock().await, thread, &mut reply.error);
                        }
                    }
                    _ => {}
                }
                // [ag] Restore each client's subscriptions after a reverse migration.
                let thread = match &message {
                    JSONRPCMessage::Response(reply) => match subscriptions.remove(&reply.id) {
                        Some(None) => reply.result.pointer("/thread/id"),
                        Some(Some(id)) => {
                            subscribed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                            None
                        }
                        None => None,
                    },
                    JSONRPCMessage::Error(reply) => {
                        subscriptions.remove(&reply.id);
                        None
                    }
                    _ => None,
                };
                if let Some(id) = thread.and_then(|value| value.as_str()).and_then(|value| ThreadId::from_string(value).ok()) {
                    subscribed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id);
                }
                match &message {
                    JSONRPCMessage::Response(reply) => { queued.remove(&reply.id); }
                    JSONRPCMessage::Error(reply) => { queued.remove(&reply.id); }
                    _ => {}
                }
                let resume = match &message {
                    JSONRPCMessage::Response(response) => resumes.remove(&response.id).map(|complete| (complete, Ok(()))),
                    JSONRPCMessage::Error(error) => resumes.remove(&error.id).map(|complete| {
                        (complete, Err(anyhow::anyhow!("The successor could not resume the chat: {}", error.error.message)))
                    }),
                    _ => None,
                };
                if let Some((complete, result)) = resume {
                    let _ = complete.send(result);
                } else {
                    forward(&writer, message).await?;
                }
                if closing.is_some() && queued.is_empty() {
                    return Ok(());
                }
            }
        }
    }
}

impl Bridge {
    pub(super) fn subscribed(&self, id: ThreadId) -> bool {
        self.1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&id)
    }
    async fn submit(&self, message: JSONRPCMessage, resume: Option<RequestId>) -> Result<()> {
        let (complete, result) = oneshot::channel();
        self.0
            .try_send(Submission {
                message,
                resume,
                complete,
            })
            .map_err(|err| anyhow::anyhow!("Cannot queue the successor request: {err}"))?;
        result
            .await
            .context("The successor disconnected before accepting the request")?
    }

    pub(super) async fn send(&self, mut message: JSONRPCMessage) -> Result<()> {
        let id = match &mut message {
            JSONRPCMessage::Response(response) => Some(&mut response.id),
            JSONRPCMessage::Error(error) => Some(&mut error.id),
            _ => None,
        };
        if let Some(id) = id {
            *id = unwrap_id(id).context("The response does not belong to the successor")?;
        }
        self.submit(message, None).await
    }

    pub(super) async fn attach(&self, id: ThreadId) -> Result<()> {
        let request_id = RequestId::String(format!("resume:{}", uuid::Uuid::now_v7()));
        let request = JSONRPCRequest {
            id: request_id.clone(),
            method: "thread/resume".to_string(),
            params: Some(serde_json::json!({"threadId": id.to_string(), "excludeTurns": true})),
            trace: None,
        };
        timeout(
            RESUME_TIMEOUT,
            self.submit(JSONRPCMessage::Request(request), Some(request_id)),
        )
        .await
        .context("The successor did not resume the chat in time")?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_app_server_protocol::JSONRPCResponse;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn ag_writer_conflicts_require_evidence_for_the_specific_chat() {
        let mut routes = super::super::Routes::default();
        routes.recovery.epoch = Some(super::super::Epoch {
            source: 1,
            target: 2,
            generation: 1,
        });
        let id = ThreadId::new();
        let mut error = crate::error_code::invalid_request("thread already has an active writer");
        routes.local = Some([ThreadId::new()].into());
        classify_writer(&routes, id, &mut error);
        assert_eq!(error.data, None);
        routes.local.as_mut().unwrap().insert(id);
        classify_writer(&routes, id, &mut error);
        assert_eq!(error.data.unwrap()["reason"], "serverUpdating");
    }

    #[tokio::test]
    async fn ag_successor_hides_resume_and_routes_approval_replies_to_the_correct_server()
    -> Result<()> {
        let home = tempfile::tempdir()?;
        let path = home.path().join("successor.sock");
        let mut listener = codex_uds::UnixListener::bind(&path).await?;
        let thread = ThreadId::new();
        let initialize = JSONRPCRequest {
            id: RequestId::Integer(1),
            method: "initialize".to_string(),
            params: Some(json!({"capabilities": {"experimentalApi": true}})),
            trace: None,
        };
        let expected = initialize.clone();
        let successor = async {
            let mut socket = tokio_tungstenite::accept_async(listener.accept().await?).await?;
            let request: JSONRPCRequest = serde_json::from_str(&read(&mut socket).await?)?;
            assert_eq!(request, expected);
            write(
                &mut socket,
                &JSONRPCMessage::Response(JSONRPCResponse {
                    id: request.id,
                    result: json!({}),
                }),
            )
            .await?;
            let initialized: JSONRPCNotification = serde_json::from_str(&read(&mut socket).await?)?;
            assert_eq!(initialized.method, "initialized");
            let resume: JSONRPCRequest = serde_json::from_str(&read(&mut socket).await?)?;
            assert_eq!(resume.method, "thread/resume");
            assert_eq!(
                resume.params,
                Some(json!({"threadId": thread.to_string(), "excludeTurns": true}))
            );
            write(
                &mut socket,
                &JSONRPCMessage::Response(JSONRPCResponse {
                    id: resume.id,
                    result: json!({}),
                }),
            )
            .await?;
            write(
                &mut socket,
                &JSONRPCMessage::Notification(JSONRPCNotification {
                    method: "remoteControl/status/changed".to_string(),
                    params: None,
                }),
            )
            .await?;
            for id in [RequestId::Integer(4), RequestId::String("4".to_string())] {
                write(
                    &mut socket,
                    &JSONRPCMessage::Request(JSONRPCRequest {
                        id: id.clone(),
                        method: "item/commandExecution/requestApproval".to_string(),
                        params: None,
                        trace: None,
                    }),
                )
                .await?;
                let approval: JSONRPCResponse = serde_json::from_str(&read(&mut socket).await?)?;
                assert_eq!(approval.id, id);
                write(
                    &mut socket,
                    &JSONRPCMessage::Notification(JSONRPCNotification {
                        method: "serverRequest/resolved".to_string(),
                        params: Some(json!({"threadId": thread.to_string(), "requestId": id})),
                    }),
                )
                .await?;
            }
            anyhow::Ok(())
        };
        let client = async {
            let (writer, mut messages) = mpsc::channel(1);
            let bridge = connect(&path, initialize, writer, std::sync::Weak::new()).await?;
            bridge.attach(thread).await?;
            for _ in 0..2 {
                let OutgoingMessage::Forwarded(request) = messages.recv().await.unwrap().message
                else {
                    panic!("Expected a forwarded approval request");
                };
                let JSONRPCMessage::Request(request) = *request else {
                    panic!("Expected the approval request first");
                };
                let response = JSONRPCMessage::Response(JSONRPCResponse {
                    id: request.id.clone(),
                    result: json!({"decision": "accept"}),
                });
                assert!(for_successor(&response));
                bridge.send(response).await?;
                let OutgoingMessage::Forwarded(notification) =
                    messages.recv().await.unwrap().message
                else {
                    panic!("Expected a forwarded notification");
                };
                let JSONRPCMessage::Notification(resolved) = *notification else {
                    panic!("Expected a resolution notice");
                };
                assert_eq!(resolved.params.unwrap()["requestId"], json!(request.id));
            }
            anyhow::Ok(())
        };
        tokio::try_join!(successor, client)?;
        Ok(())
    }
}
