//! [ag] Each client keeps its initialization options and its own successor connection.

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use codex_app_server_protocol::JSONRPCError;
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
use std::collections::BTreeMap;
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
pub(super) struct Bridge(
    mpsc::Sender<Submission>,
    Subscriptions,
    mpsc::Sender<QueuedOutgoingMessage>,
);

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
    let outbound = writer.clone();
    tokio::spawn(async move {
        if let Err(error) = relay(socket, writer, rx, subscribed, routes).await {
            tracing::warn!(%error, "The client lost its connection to the successor");
        }
    });
    Ok(Bridge(tx, subscriptions, outbound))
}

// The two servers can issue the same approval ID. Keep integer and string IDs distinct.
fn wrap(id: &RequestId) -> Result<RequestId> {
    if super::question::thread(id).is_some() {
        return Ok(id.clone());
    }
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

// [ag] Keep correlation metadata only. Private IDs prevent late replies from
// satisfying a later request that reuses the original client ID.
const MAX_RECEIPT_BYTES: usize = 256 * 1024;
const RECEIPT_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
enum Operation {
    Subscribe(Option<ThreadId>),
    Unsubscribe(Option<ThreadId>),
    Queue,
}

impl Operation {
    fn for_request(request: &JSONRPCRequest) -> Option<Self> {
        match request.method.as_str() {
            "thread/start" | "thread/fork" => Some(Self::Subscribe(None)),
            "thread/resume" => Some(Self::Subscribe(super::thread_id(request))),
            "thread/unsubscribe" => Some(Self::Unsubscribe(super::thread_id(request))),
            method if method.starts_with("thread/queue/") => Some(Self::Queue),
            _ => None,
        }
    }
}

struct Receipt {
    original: RequestId,
    operation: Operation,
    resume: Option<Completion>,
    deadline: tokio::time::Instant,
}

impl Receipt {
    fn bytes(id: &RequestId) -> usize {
        size_of::<Self>()
            + match id {
                RequestId::String(id) => id.capacity(),
                RequestId::Integer(_) => 0,
            }
    }

    async fn expire(self, writer: &mpsc::Sender<QueuedOutgoingMessage>) -> Result<()> {
        if let Some(resume) = self.resume {
            let _ = resume.send(Err(anyhow::anyhow!(
                "The successor did not confirm the attachment"
            )));
            return Ok(());
        }
        let error = crate::error_code::internal_error(
            "Codex could not confirm whether the operation completed. Check the conversation before retrying.",
        );
        forward(
            writer,
            JSONRPCMessage::Error(JSONRPCError {
                id: self.original,
                error,
            }),
        )
        .await
    }
}

struct Receipts {
    prefix: String,
    next: u64,
    pending: BTreeMap<u64, Receipt>,
    bytes: usize,
}

impl Receipts {
    fn new() -> Self {
        Self {
            prefix: format!("handoff:{}:", uuid::Uuid::now_v7()),
            next: 0,
            pending: BTreeMap::new(),
            bytes: 0,
        }
    }

    fn track(
        &mut self,
        request: &mut JSONRPCRequest,
        operation: Operation,
        resume: Option<Completion>,
    ) -> std::result::Result<(), Option<Completion>> {
        let bytes = Receipt::bytes(&request.id);
        if self.pending.len() >= CHANNEL_CAPACITY || bytes > MAX_RECEIPT_BYTES - self.bytes {
            return Err(resume);
        }
        self.next += 1;
        // [ag] The receiver recognizes internal attachments by their resume UUID.
        // They already have unique IDs and must bypass queue dispatch.
        let original = if resume.is_some() {
            request.id.clone()
        } else {
            let id = RequestId::String(format!("{}{}", self.prefix, self.next));
            std::mem::replace(&mut request.id, id)
        };
        self.pending.insert(
            self.next,
            Receipt {
                original,
                operation,
                resume,
                deadline: tokio::time::Instant::now() + RECEIPT_TIMEOUT,
            },
        );
        self.bytes += bytes;
        Ok(())
    }

    fn remove(&mut self, key: u64) -> Option<Receipt> {
        let receipt = self.pending.remove(&key)?;
        self.bytes -= Receipt::bytes(&receipt.original);
        Some(receipt)
    }

    fn key(&self, id: &RequestId) -> Option<u64> {
        if crate::outgoing_message::is_bridge_resume(id) {
            return self.pending.iter().find_map(|(&key, receipt)| {
                (receipt.resume.is_some() && &receipt.original == id).then_some(key)
            });
        }
        let RequestId::String(id) = id else {
            return None;
        };
        id.strip_prefix(&self.prefix)?.parse().ok()
    }

    fn oldest(&self) -> Option<(u64, tokio::time::Instant)> {
        self.pending
            .first_key_value()
            .map(|(&key, entry)| (key, entry.deadline))
    }

    fn has_queued(&self) -> bool {
        self.pending
            .values()
            .any(|entry| matches!(entry.operation, Operation::Queue))
    }
}

async fn reject(writer: &mpsc::Sender<QueuedOutgoingMessage>, id: RequestId) -> Result<()> {
    let mut error = crate::error_code::invalid_request(
        "The daemon is busy. Codex did not send this request. Retry after the update.",
    );
    error.code = crate::error_code::OVERLOADED_ERROR_CODE;
    forward(writer, JSONRPCMessage::Error(JSONRPCError { id, error })).await
}

async fn relay(
    mut socket: Socket,
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    mut rx: mpsc::Receiver<Submission>,
    subscribed: Subscriptions,
    routes: std::sync::Weak<tokio::sync::Mutex<super::Routes>>,
) -> Result<()> {
    let mut receipts = Receipts::new();
    let mut closing = None;
    loop {
        let oldest = receipts.oldest();
        tokio::select! {
            _ = writer.closed() => return Ok(()),
            // [ag] Keep the queue receipt after a handoff ends if the client is still connected.
            () = async { if let Some(deadline) = closing { tokio::time::sleep_until(deadline).await } }, if closing.is_some() => {
                for receipt in receipts.pending.into_values() {
                    if matches!(receipt.operation, Operation::Queue) {
                        receipt.expire(&writer).await?;
                    }
                }
                return Ok(());
            }
            () = async { if let Some((_, deadline)) = oldest { tokio::time::sleep_until(deadline).await } }, if oldest.is_some() => {
                if let Some((key, _)) = oldest && let Some(expired) = receipts.remove(key) {
                    expired.expire(&writer).await?;
                }
                if closing.is_some() && !receipts.has_queued() {
                    return Ok(());
                }
            }
            submission = rx.recv(), if closing.is_none() => {
                let Some(Submission { mut message, resume, complete }) = submission else {
                    if !receipts.has_queued() {
                        return Ok(());
                    }
                    closing = Some(tokio::time::Instant::now() + IO_TIMEOUT);
                    continue;
                };
                if complete.is_closed() {
                    continue;
                }
                let mut sent = Some(complete);
                if let JSONRPCMessage::Request(request) = &mut message
                    && let Some(operation) = Operation::for_request(request) {
                    let attach = if resume.is_some() { sent.take() } else { None };
                    if let Err(internal) = receipts.track(request, operation, attach) {
                        if let Some(complete) = internal {
                            let _ = complete.send(Err(anyhow::anyhow!("Too many pending handoff requests")));
                        } else {
                            reject(&writer, request.id.clone()).await?;
                            if let Some(complete) = sent {
                                let _ = complete.send(Ok(()));
                            }
                        }
                        continue;
                    }
                }
                write(&mut socket, &message).await?;
                if let Some(complete) = sent {
                    let _ = complete.send(Ok(()));
                }
            }
            result = read(&mut socket) => {
                let mut message = serde_json::from_str(&result?)?;
                let reply_id = match &message {
                    JSONRPCMessage::Response(reply) => Some(&reply.id),
                    JSONRPCMessage::Error(reply) => Some(&reply.id),
                    JSONRPCMessage::Notification(event) if event.method == "thread/closed" => {
                        if let Some(id) = event.params.as_ref()
                            .and_then(|params| params.get("threadId"))
                            .and_then(|value| value.as_str())
                            .and_then(|value| ThreadId::from_string(value).ok()) {
                            subscribed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
                        }
                        None
                    }
                    _ => None,
                };
                let key = reply_id.and_then(|id| receipts.key(id));
                if key.is_none() && reply_id.is_some_and(crate::outgoing_message::is_bridge_resume) {
                    continue;
                }
                if let Some(key) = key {
                    let Some(receipt) = receipts.remove(key) else {
                        // This request expired. The client has already received its outcome.
                        continue;
                    };
                    let result = match &mut message {
                        JSONRPCMessage::Response(reply) => {
                            reply.id = receipt.original;
                            let mut active = subscribed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            match receipt.operation {
                                Operation::Subscribe(_) => {
                                    if let Some(id) = reply.result.pointer("/thread/id")
                                        .and_then(|value| value.as_str())
                                        .and_then(|value| ThreadId::from_string(value).ok()) {
                                        active.insert(id);
                                    }
                                }
                                Operation::Unsubscribe(Some(id)) => { active.remove(&id); }
                                _ => {}
                            }
                            Ok(())
                        }
                        JSONRPCMessage::Error(reply) => {
                            reply.id = receipt.original;
                            if let Operation::Subscribe(Some(thread)) = receipt.operation
                                && reply.error.message.contains("already has an active writer")
                                && let Some(routes) = routes.upgrade() {
                                classify_writer(&*routes.lock().await, thread, &mut reply.error);
                            }
                            Err(anyhow::anyhow!("The successor refused to resume the chat"))
                        }
                        _ => unreachable!("Only a reply can resolve a request"),
                    };
                    if let Some(complete) = receipt.resume {
                        let _ = complete.send(result);
                        continue;
                    }
                }
                forward(&writer, message).await?;
                if closing.is_some() && !receipts.has_queued() {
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
        match self.0.try_send(Submission {
            message,
            resume,
            complete,
        }) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(Submission {
                message: JSONRPCMessage::Request(request),
                resume: None,
                ..
            })) => {
                return reject(&self.2, request.id).await;
            }
            Err(mpsc::error::TrySendError::Full(submission)) => {
                timeout(IO_TIMEOUT, self.0.send(submission))
                    .await
                    .context("The successor is still busy")?
                    .map_err(|_| anyhow::anyhow!("The successor disconnected"))?;
            }
            Err(mpsc::error::TrySendError::Closed(_)) => bail!("The successor disconnected"),
        }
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
        if let Some(id) = id
            && super::question::thread(id).is_none()
        {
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
    fn ag_handoff_limits_outstanding_receipts_and_reuses_capacity() {
        let mut receipts = Receipts::new();
        let mut request = JSONRPCRequest {
            id: RequestId::String("x".repeat(MAX_RECEIPT_BYTES)),
            method: "thread/queue/add".into(),
            params: None,
            trace: None,
        };
        assert!(
            receipts
                .track(&mut request, Operation::Queue, None)
                .is_err()
        );
        let mut first = None;
        for index in 0..CHANNEL_CAPACITY {
            request.id = RequestId::Integer(index as i64);
            assert!(receipts.track(&mut request, Operation::Queue, None).is_ok());
            first.get_or_insert_with(|| request.id.clone());
        }
        request.id = RequestId::Integer(0);
        assert!(
            receipts
                .track(&mut request, Operation::Subscribe(None), None)
                .is_err()
        );
        let old = receipts.key(&first.unwrap()).unwrap();
        let released = receipts.remove(old).unwrap();
        assert_eq!(released.original, request.id);
        assert!(
            receipts
                .track(&mut request, Operation::Subscribe(None), None)
                .is_ok()
        );
        assert!(receipts.remove(old).is_none());
        assert_ne!(receipts.key(&request.id), Some(old));
    }

    #[tokio::test]
    async fn ag_bridge_expires_receipts_without_replaying_or_forwarding_late_results() -> Result<()>
    {
        let home = tempfile::tempdir()?;
        let path = home.path().join("successor.sock");
        let mut listener = codex_uds::UnixListener::bind(&path).await?;
        let (writer, mut messages) = mpsc::channel(4);
        let request = |method: &str| JSONRPCRequest {
            id: RequestId::Integer(1),
            method: method.into(),
            params: None,
            trace: None,
        };
        let handshake = async {
            let mut socket = tokio_tungstenite::accept_async(listener.accept().await?).await?;
            let init: JSONRPCRequest = serde_json::from_str(&read(&mut socket).await?)?;
            write(
                &mut socket,
                &JSONRPCMessage::Response(JSONRPCResponse {
                    id: init.id,
                    result: json!({}),
                }),
            )
            .await?;
            let _initialized = read(&mut socket).await?;
            anyhow::Ok(socket)
        };
        let (bridge, mut successor) = tokio::try_join!(
            connect(&path, request("initialize"), writer, std::sync::Weak::new()),
            handshake
        )?;
        let queue = JSONRPCMessage::Request(request("thread/queue/add"));
        bridge.send(queue.clone()).await?;
        let earlier: JSONRPCRequest = serde_json::from_str(&read(&mut successor).await?)?;
        tokio::time::pause();
        tokio::time::advance(RECEIPT_TIMEOUT).await;
        let expired = timeout(IO_TIMEOUT, messages.recv()).await?.unwrap();
        tokio::time::resume();
        let OutgoingMessage::Forwarded(error) = expired.message else {
            panic!("Expected an unknown outcome");
        };
        let JSONRPCMessage::Error(error) = *error else {
            panic!("Expected an error")
        };
        assert_eq!(error.id, RequestId::Integer(1));
        assert_eq!(error.error.code, crate::error_code::INTERNAL_ERROR_CODE);
        bridge.send(queue).await?;
        let current: JSONRPCRequest = serde_json::from_str(&read(&mut successor).await?)?;
        for (id, value) in [(earlier.id, "expired"), (current.id, "current")] {
            write(
                &mut successor,
                &JSONRPCMessage::Response(JSONRPCResponse {
                    id,
                    result: json!(value),
                }),
            )
            .await?;
        }
        let OutgoingMessage::Forwarded(reply) = messages.recv().await.unwrap().message else {
            panic!("Expected a queue receipt");
        };
        assert_eq!(
            *reply,
            JSONRPCMessage::Response(JSONRPCResponse {
                id: RequestId::Integer(1),
                result: json!("current")
            })
        );
        Ok(())
    }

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
            assert!(crate::outgoing_message::is_bridge_resume(&resume.id));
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
