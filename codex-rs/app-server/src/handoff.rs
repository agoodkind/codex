//! [ag] Keep the public connection while each conversation changes servers.

mod bridge;
mod successor;
#[cfg(test)]
mod tests;
mod transfer;

use crate::message_processor::MessageProcessor;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::ServerNotification;
use codex_app_server_protocol::ThreadServerChangedNotification;
use codex_app_server_transport::ConnectionId;
use codex_app_server_transport::QueuedOutgoingMessage;
use codex_app_server_transport::TransportEvent;
use codex_protocol::ThreadId;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use successor::Command;
pub(super) use successor::Successor;
use tokio::sync::Mutex;
use tokio::sync::OnceCell;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

pub(crate) fn version() -> String {
    let upstream = env!("CARGO_PKG_VERSION");
    match option_env!("CODEX_FORK_REVISION") {
        Some(revision) if !revision.is_empty() => format!("{upstream}+ag.{revision}"),
        _ => upstream.to_string(),
    }
}

struct Peer {
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    disconnect: Option<CancellationToken>,
    initialize: Option<JSONRPCRequest>,
    bridge: Arc<OnceCell<bridge::Bridge>>,
}

type Pending = Vec<(ConnectionId, JSONRPCMessage)>;

#[derive(Default)]
struct Routes {
    peers: HashMap<ConnectionId, Peer>,
    local: Option<HashSet<ThreadId>>,
    restore: Vec<(transfer::Transfer, Vec<ConnectionId>)>,
    transferring: HashMap<ThreadId, Pending>,
}

#[derive(Clone)]
pub(super) struct Router {
    path: PathBuf,
    events: mpsc::WeakSender<TransportEvent>,
    routes: Arc<Mutex<Routes>>,
}

fn thread_id(request: &JSONRPCRequest) -> Option<ThreadId> {
    let params = request.params.as_ref()?;
    let value = params.get("threadId").or_else(|| params.get("thread_id"))?;
    ThreadId::from_string(value.as_str()?).ok()
}

#[derive(Debug, PartialEq)]
enum Destination {
    Local,
    Successor,
    Buffered,
}

impl From<bool> for Destination {
    fn from(forward: bool) -> Self {
        if forward {
            Self::Successor
        } else {
            Self::Local
        }
    }
}

impl Routes {
    fn destination(&mut self, client: ConnectionId, message: &JSONRPCMessage) -> Destination {
        let Some(local) = self.local.as_ref() else {
            return Destination::Local;
        };
        let JSONRPCMessage::Request(request) = message else {
            return bridge::for_successor(message).into();
        };
        if let Some(id) = thread_id(request) {
            if let Some(pending) = self.transferring.get_mut(&id) {
                pending.push((client, message.clone()));
                return Destination::Buffered;
            }
            return (!local.contains(&id)).into();
        }
        matches!(
            request.method.as_str(),
            "thread/start" | "thread/resume" | "thread/fork"
        )
        .into()
    }
}

impl Router {
    pub(super) fn new(path: PathBuf, events: mpsc::WeakSender<TransportEvent>) -> Self {
        Self {
            path,
            events,
            routes: Arc::default(),
        }
    }

    pub(super) async fn open(
        &self,
        id: ConnectionId,
        writer: mpsc::Sender<QueuedOutgoingMessage>,
        disconnect: Option<CancellationToken>,
    ) {
        self.routes.lock().await.peers.insert(
            id,
            Peer {
                writer,
                disconnect,
                initialize: None,
                bridge: Arc::default(),
            },
        );
    }

    pub(super) async fn close(&self, id: ConnectionId) {
        self.routes.lock().await.peers.remove(&id);
    }

    pub(super) async fn initialize(&self, id: ConnectionId, message: &JSONRPCMessage) {
        if let JSONRPCMessage::Request(request) = message
            && request.method == "initialize"
            && let Some(peer) = self.routes.lock().await.peers.get_mut(&id)
        {
            peer.initialize = Some(request.clone());
        }
    }

    async fn bridge(&self, id: ConnectionId) -> Result<bridge::Bridge> {
        let (cell, initialize, writer) = {
            let routes = self.routes.lock().await;
            let peer = routes.peers.get(&id).context("The client disconnected")?;
            (
                peer.bridge.clone(),
                peer.initialize
                    .clone()
                    .context("The client did not initialize")?,
                peer.writer.clone(),
            )
        };
        cell.get_or_try_init(|| bridge::connect(&self.path, initialize, writer))
            .await
            .cloned()
    }

    async fn send(&self, id: ConnectionId, message: JSONRPCMessage) {
        let result = async { self.bridge(id).await?.send(message).await }.await;
        if let Err(error) = result {
            tracing::warn!("Cannot forward the client request: {error:#}");
            if let Some(peer) = self.routes.lock().await.peers.get(&id)
                && let Some(token) = &peer.disconnect
            {
                token.cancel();
            }
        }
    }

    pub(super) async fn route(&self, id: ConnectionId, message: &JSONRPCMessage) -> bool {
        let choice = {
            let mut routes = self.routes.lock().await;
            routes.destination(id, message)
        };
        match choice {
            Destination::Local => false,
            Destination::Successor => {
                self.send(id, message.clone()).await;
                true
            }
            Destination::Buffered => true,
        }
    }

    async fn command(&self, command: Command) -> Result<String> {
        bridge::command(
            &self.path,
            format!("transfer:{}", serde_json::to_string(&command)?),
        )
        .await
    }

    async fn adopt(&self, transfer: &transfer::Transfer, clients: &[ConnectionId]) -> Result<()> {
        let id = transfer.id;
        ensure!(
            self.command(Command::Load(Box::new(transfer.clone())))
                .await?
                == "loaded",
            "Cannot load conversation {id}"
        );
        for client in clients {
            let result = async { self.bridge(*client).await?.attach(id).await }.await;
            if self.routes.lock().await.peers.contains_key(client) {
                result?;
            }
        }
        ensure!(
            self.command(Command::Resume(id)).await? == "running",
            "Cannot continue conversation {id}"
        );
        Ok(())
    }

    async fn finish(&self, id: ThreadId) {
        // Flush older requests first, including a resume submitted during the change.
        loop {
            let batch = {
                let mut routes = self.routes.lock().await;
                let Some(pending) = routes.transferring.get_mut(&id) else {
                    return;
                };
                if pending.is_empty() {
                    routes.transferring.remove(&id);
                    if let Some(local) = &mut routes.local {
                        local.remove(&id);
                    }
                    return;
                }
                std::mem::take(pending)
            };
            for (client, message) in batch {
                self.send(client, message).await;
            }
        }
    }

    async fn notice(
        processor: &MessageProcessor,
        clients: &[ConnectionId],
        id: ThreadId,
        version: String,
        retiring: bool,
        updating: bool,
    ) {
        if clients.is_empty() {
            return;
        }
        let status = ServerNotification::ThreadServerChanged(ThreadServerChangedNotification {
            thread_id: id.to_string(),
            version,
            retiring,
            updating,
        });
        processor
            .thread_processor
            .outgoing
            .send_server_notification_to_connections(clients, status)
            .await;
    }

    async fn move_chat(
        &self,
        processor: &MessageProcessor,
        id: ThreadId,
        target: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let subscribers = &processor.thread_processor.thread_state_manager;
        let mut clients = subscribers.subscribed_connection_ids(id).await;
        Self::notice(processor, &clients, id, version(), true, false).await;
        loop {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let released = transfer::release(processor, id, cancel, async || {
                self.routes.lock().await.transferring.insert(id, Vec::new());
                clients = subscribers.subscribed_connection_ids(id).await;
                Self::notice(processor, &clients, id, version(), true, true).await;
            })
            .await?;
            if let Some(transfer) = released {
                if let Err(error) = self.adopt(&transfer, &clients).await {
                    // A lost commit reply does not grant permission to repeat the turn.
                    match self.command(Command::Discard(id)).await?.as_str() {
                        "running" => {}
                        "released" => {
                            self.routes.lock().await.restore.push((transfer, clients));
                            return Err(error);
                        }
                        _ => anyhow::bail!("The successor could not release conversation {id}"),
                    }
                }
                Self::notice(processor, &clients, id, target.to_owned(), false, false).await;
                self.finish(id).await;
                return Ok(());
            }
            if processor
                .thread_processor
                .thread_manager
                .get_thread(id)
                .await
                .is_err()
            {
                self.routes.lock().await.transferring.entry(id).or_default();
                self.finish(id).await;
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    async fn transfer_chats(
        &self,
        processor: &MessageProcessor,
        target: &str,
        started: oneshot::Sender<()>,
        mut ready: oneshot::Sender<()>,
        confirm: oneshot::Receiver<()>,
    ) -> Result<()> {
        let mut admission = processor.turn_admission.subscribe_active();
        admission.wait_for(|count| *count == 0).await?;
        let manager = &processor.thread_processor.thread_manager;
        let ids = manager.list_thread_ids().await;
        self.routes.lock().await.local = Some(ids.iter().copied().collect());
        processor.thread_processor.outgoing.set_retiring(true);
        started
            .send(())
            .map_err(|_| anyhow::anyhow!("The updater disconnected"))?;
        let cancel = CancellationToken::new();
        let mut transfers = ids
            .into_iter()
            .map(|id| self.move_chat(processor, id, target, &cancel))
            .collect::<FuturesUnordered<_>>();
        let mut failure = None;
        // Once a writer closes, finish adopting that conversation before returning an error.
        while !transfers.is_empty() {
            let result = tokio::select! {
                _ = ready.closed(), if !cancel.is_cancelled() => Err(anyhow::anyhow!("The updater canceled the handoff")),
                Some(result) = transfers.next() => result,
            };
            if let Err(error) = result {
                cancel.cancel();
                failure.get_or_insert(error);
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        processor.thread_processor.outgoing.wait_for_replies().await;
        admission.wait_for(|count| *count == 0).await?;
        ensure!(
            manager.list_thread_ids().await.is_empty(),
            "A conversation opened on the retiring server"
        );
        ready
            .send(())
            .map_err(|_| anyhow::anyhow!("The updater disconnected before promotion"))?;
        confirm.await?;
        Ok(())
    }

    async fn restore(
        processor: &MessageProcessor,
        transfer: &transfer::Transfer,
        clients: Vec<ConnectionId>,
    ) -> Result<()> {
        let id = transfer.id;
        let _queue = match &processor.thread_queue_processor.service {
            Some(service) => Some(service.dispatch_guard(id).await),
            None => None,
        };
        transfer::load(processor, transfer).await?;
        processor.try_attach_thread_listener(id, clients).await;
        transfer::resume(processor, transfer).await
    }

    async fn rollback(&self, processor: &MessageProcessor) {
        let restore = std::mem::take(&mut self.routes.lock().await.restore);
        for (transfer, clients) in restore {
            if let Err(error) = Self::restore(processor, &transfer, clients).await {
                tracing::error!(id=%transfer.id,"Cannot restore the released conversation: {error:#}");
            }
        }
        processor.thread_processor.outgoing.set_retiring(false);
        let pending = {
            let mut routes = self.routes.lock().await;
            routes.local = None;
            for peer in routes.peers.values_mut() {
                if peer.bridge.get().is_some()
                    && let Some(token) = &peer.disconnect
                {
                    token.cancel();
                }
                peer.bridge = Arc::default();
            }
            std::mem::take(&mut routes.transferring)
        };
        for id in processor
            .thread_processor
            .thread_manager
            .list_thread_ids()
            .await
        {
            let clients = processor
                .thread_processor
                .thread_state_manager
                .subscribed_connection_ids(id)
                .await;
            Self::notice(processor, &clients, id, version(), false, false).await;
        }
        if let Some(events) = self.events.upgrade() {
            for (connection_id, message) in pending.into_values().flatten() {
                let _ = events
                    .send(TransportEvent::IncomingMessage {
                        connection_id,
                        message,
                    })
                    .await;
            }
        }
    }

    pub(super) async fn run(
        self,
        processor: Arc<MessageProcessor>,
        target: String,
        started: oneshot::Sender<()>,
        ready: oneshot::Sender<()>,
        confirm: oneshot::Receiver<()>,
    ) -> bool {
        let verified = bridge::command(&self.path, "transfer:version".to_owned()).await;
        if verified.as_ref().ok() != Some(&target) {
            tracing::warn!("The private server did not confirm the expected release {target}");
            return false;
        }
        #[cfg(unix)]
        let _environment = match codex_app_server_transport::mirror_launch_environment(&self.path)
            .await
        {
            Ok(guard) => guard,
            Err(error) => {
                tracing::warn!("Cannot share the launch environment with the successor: {error}");
                return false;
            }
        };
        let Some(pause) = processor.turn_admission.pause_for_handoff() else {
            return false;
        };
        match self
            .transfer_chats(&processor, &target, started, ready, confirm)
            .await
        {
            Ok(()) => {
                processor.turn_admission.begin_drain();
                true
            }
            Err(error) => {
                tracing::warn!("Cannot finish the daemon update: {error:#}");
                drop(pause);
                self.rollback(&processor).await;
                false
            }
        }
    }
}
