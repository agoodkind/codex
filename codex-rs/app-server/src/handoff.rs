//! [ag] Keep the public connection while each conversation changes servers.

mod bridge;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod recovery;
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

// [ag] Only temporary conversations restored in memory support reattachment.
pub(crate) struct MigratedTemporary;

struct Peer {
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    disconnect: Option<CancellationToken>,
    initialize: Option<JSONRPCRequest>,
    bridge: Arc<OnceCell<bridge::Bridge>>,
    owns_successor_chat: bool,
}

type Pending = Vec<(ConnectionId, JSONRPCMessage)>;

#[derive(Default)]
struct Routes {
    peers: HashMap<ConnectionId, Peer>,
    local: Option<HashSet<ThreadId>>,
    // [ag] During rollback, start new chats here and keep serving existing writers.
    returning: Option<HashSet<ThreadId>>,
    live: bool,
    restore: Vec<(transfer::Transfer, Vec<ConnectionId>)>,
    transferring: HashMap<ThreadId, Pending>,
}

#[derive(Clone)]
pub(super) struct Router {
    path: PathBuf,
    live: bool,
    replay: mpsc::UnboundedSender<TransportEvent>,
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
    Queue,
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
            if let Some(returning) = &self.returning {
                return returning.contains(&id).into();
            }
            // [ag] The successor can persist follow-ups before the old writer
            // finishes. Steering and answers still target the running operation.
            if self.live
                && matches!(
                    request.method.as_str(),
                    "thread/queue/add"
                        | "thread/queue/list"
                        | "thread/queue/update"
                        | "thread/queue/delete"
                        | "thread/queue/reorder"
                )
            {
                return Destination::Queue;
            }
            return (!local.contains(&id)).into();
        }
        if self.returning.is_some() {
            return Destination::Local;
        }
        matches!(
            request.method.as_str(),
            "thread/start" | "thread/resume" | "thread/fork"
        )
        .into()
    }
}

impl Router {
    pub(super) fn new(path: PathBuf, replay: mpsc::UnboundedSender<TransportEvent>) -> Self {
        Self {
            path,
            live: false,
            replay,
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
                owns_successor_chat: false,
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
            self.disconnect(id).await;
        }
    }

    async fn disconnect(&self, id: ConnectionId) {
        if let Some(peer) = self.routes.lock().await.peers.get(&id)
            && let Some(token) = &peer.disconnect
        {
            token.cancel();
        }
    }

    pub(super) async fn route(&self, id: ConnectionId, message: &JSONRPCMessage) -> bool {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let JSONRPCMessage::Request(request) = message
            && request.method == "thread/resume"
            && let Some(thread) = thread_id(request)
            && self.needs_owner_check(thread).await
        {
            // A running turn can spawn another agent after rollback begins.
            if let Err(error) = self.refresh_owners().await {
                tracing::warn!(%thread, "Cannot verify the private writer: {error:#}");
                self.disconnect(id).await;
                return true;
            }
        }
        let choice = {
            let mut routes = self.routes.lock().await;
            routes.destination(id, message)
        };
        match choice {
            Destination::Local => false,
            Destination::Successor => {
                if let Some(peer) = self.routes.lock().await.peers.get_mut(&id) {
                    peer.owns_successor_chat = true;
                }
                self.send(id, message.clone()).await;
                true
            }
            Destination::Queue => {
                self.send(id, message.clone()).await;
                true
            }
            Destination::Buffered => true,
        }
    }

    async fn command(&self, command: Command) -> Result<String> {
        let encoded = format!("transfer:{}", serde_json::to_string(&command)?);
        let result = if self.live && matches!(command, Command::Discard(_) | Command::Status(_)) {
            bridge::ownership(&self.path, encoded).await
        } else {
            bridge::command(&self.path, encoded).await
        };
        if !self.live || result.is_ok() {
            return result;
        }
        // [ag] A missing receipt cannot authorize a second turn or a second writer.
        let id = match &command {
            Command::Load(transfer) => transfer.id,
            Command::Resume(id) | Command::Discard(id) => *id,
            _ => return result,
        };
        let query = format!("transfer:{}", serde_json::to_string(&Command::Status(id))?);
        let state = bridge::ownership(&self.path, query).await?;
        if matches!(command, Command::Discard(_)) && matches!(state.as_str(), "waiting" | "loaded")
        {
            let discard = format!("transfer:{}", serde_json::to_string(&command)?);
            return bridge::ownership(&self.path, discard).await;
        }
        Ok(state)
    }

    async fn adopt(&self, transfer: &transfer::Transfer, clients: &[ConnectionId]) -> Result<()> {
        let id = transfer.id;
        #[cfg(unix)]
        transfer.send_snapshots(&self.path).await?;
        ensure!(
            self.command(Command::Load(Box::new(transfer.clone())))
                .await?
                == "loaded",
            "Cannot load conversation {id}"
        );
        for member in transfer.members() {
            let attached = if member.id == id {
                clients
            } else {
                member.clients.as_slice()
            };
            for client in attached {
                let result = async { self.bridge(*client).await?.attach(member.id).await }.await;
                if self.routes.lock().await.peers.contains_key(client) {
                    result?;
                }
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

    // [ag] Route and dispatch run on the transport loop. Once the last
    // admitted request finishes, buffer later requests before closing Core.
    async fn reserve(
        &self,
        admission: &crate::turn_admission::TurnAdmission,
        id: ThreadId,
    ) -> bool {
        self.reserve_tree(admission, &[id]).await
    }

    async fn reserve_tree(
        &self,
        admission: &crate::turn_admission::TurnAdmission,
        ids: &[ThreadId],
    ) -> bool {
        let mut routes = self.routes.lock().await;
        if !admission.reserve_chats(ids) {
            return false;
        }
        for &id in ids {
            routes.transferring.insert(id, Vec::new());
        }
        true
    }

    async fn defer(&self, admission: &crate::turn_admission::TurnAdmission, id: ThreadId) {
        if let Some(pending) = self.routes.lock().await.transferring.remove(&id) {
            admission.allow_local([id]);
            self.replay_local(pending);
        }
    }

    fn replay_local(&self, pending: Pending) {
        for (connection_id, message) in pending {
            if self
                .replay
                .send(TransportEvent::IncomingMessage {
                    connection_id,
                    message,
                })
                .is_err()
            {
                tracing::warn!("The local dispatcher closed during handoff");
                return;
            }
        }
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
        let started = tokio::time::Instant::now();
        let mut status = processor
            .thread_processor
            .thread_watch_manager
            .subscribe(id)
            .await;
        let mut last = None;
        let mut delay = Duration::from_millis(250);
        loop {
            if cancel.is_cancelled() {
                return Ok(());
            }
            let mut admissions = processor.turn_admission.subscribe_active();
            let released = transfer::release(processor, id, cancel, self, &mut clients).await?;
            let reason = match released {
                transfer::Release::Deferred(reason) => reason,
                transfer::Release::Gone => {
                    self.routes.lock().await.transferring.entry(id).or_default();
                    self.finish(id).await;
                    tracing::info!(%id, elapsed_ms = started.elapsed().as_millis(), "Released closed chat");
                    return Ok(());
                }
                transfer::Release::Ready(transfer) => {
                    if let Err(error) = self.adopt(&transfer, &clients).await {
                        // A lost commit reply does not grant permission to repeat the turn.
                        match self.command(Command::Discard(id)).await?.as_str() {
                            "running" => {}
                            "released" => {
                                self.routes.lock().await.restore.push((*transfer, clients));
                                return Err(error);
                            }
                            _ => anyhow::bail!("The successor could not release conversation {id}"),
                        }
                    }
                    for member in transfer.members() {
                        {
                            let mut routes = self.routes.lock().await;
                            for client in &member.clients {
                                if let Some(peer) = routes.peers.get_mut(client) {
                                    peer.owns_successor_chat = true;
                                }
                            }
                        }
                        Self::notice(
                            processor,
                            &member.clients,
                            member.id,
                            target.to_owned(),
                            false,
                            false,
                        )
                        .await;
                        self.finish(member.id).await;
                    }
                    tracing::info!(%id, owner = target, elapsed_ms = started.elapsed().as_millis(), "Transferred chat");
                    return Ok(());
                }
            };
            self.defer(&processor.turn_admission, id).await;
            if last != Some(reason) {
                tracing::info!(%id, ?reason, "Waiting to transfer chat");
                last = Some(reason);
                delay = Duration::from_millis(250);
            }
            // Some resources, including background commands, lack a state notification.
            tokio::select! {
                () = cancel.cancelled() => return Ok(()),
                Ok(()) = status.changed() => delay = Duration::from_millis(250),
                Ok(()) = admissions.changed(), if reason == transfer::Blocker::ClientRequest => {},
                () = tokio::time::sleep(delay) => delay = (delay * 2).min(Duration::from_secs(5)),
            }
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
        // [ag] A turn on the current owner can spawn or reload children after this snapshot.
        let mut created = processor.thread_created_receiver();
        let ids = manager.list_thread_ids().await;
        processor.turn_admission.allow_local(ids.iter().copied());
        {
            let mut routes = self.routes.lock().await;
            routes.live = self.live;
            routes.local = Some(ids.iter().copied().collect());
        }
        processor.thread_processor.outgoing.set_retiring(true);
        started
            .send(())
            .map_err(|_| anyhow::anyhow!("The updater disconnected"))?;
        let cancel = CancellationToken::new();
        let mut scheduled = if self.live {
            transfer::roots(processor, &ids).await
        } else {
            ids.into_iter().collect()
        };
        let mut transfers = scheduled
            .iter()
            .copied()
            .map(|id| self.move_chat(processor, id, target, &cancel))
            .collect::<FuturesUnordered<_>>();
        let mut failure = None;
        // Once a writer closes, finish adopting that conversation before returning an error.
        while !transfers.is_empty() {
            let result = tokio::select! {
                _ = ready.closed(), if !cancel.is_cancelled() => Err(anyhow::anyhow!("The updater canceled the handoff")),
                event = created.recv(), if !cancel.is_cancelled() => match event {
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => anyhow::bail!("Thread creation stopped during handoff"),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Ok(()),
                },
                Some(result) = transfers.next() => result,
            };
            if let Err(error) = result {
                cancel.cancel();
                failure.get_or_insert(error);
            }
            if !cancel.is_cancelled() {
                // Reconcile after completion too. The same child ID can reopen
                // while its previous writer finishes shutdown.
                let ids = manager.list_thread_ids().await;
                let independent = if self.live {
                    transfer::roots(processor, &ids).await
                } else {
                    ids.iter().copied().collect()
                };
                let mut routes = self.routes.lock().await;
                let local = routes.local.as_mut().context("Missing handoff routes")?;
                scheduled.retain(|id| local.contains(id));
                for id in ids {
                    if local.insert(id) {
                        processor.turn_admission.allow_local([id]);
                    }
                    if independent.contains(&id) && scheduled.insert(id) {
                        transfers.push(self.move_chat(processor, id, target, &cancel));
                    }
                }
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
        let _agents = transfer::load(processor, transfer).await?;
        processor.try_attach_thread_listener(id, clients).await;
        for child in &transfer.children {
            processor
                .try_attach_thread_listener(child.id, child.clients.clone())
                .await;
        }
        transfer::resume(processor, transfer).await
    }

    async fn restore_local(&self, processor: &MessageProcessor) {
        let restore = std::mem::take(&mut self.routes.lock().await.restore);
        for (transfer, clients) in restore {
            if let Err(error) = Self::restore(processor, &transfer, clients).await {
                tracing::error!(id=%transfer.id,"Cannot restore the released conversation: {error:#}");
            }
        }
        processor.thread_processor.outgoing.set_retiring(false);
        let pending = {
            let mut routes = self.routes.lock().await;
            routes.live = false;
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
        for batch in pending.into_values() {
            self.replay_local(batch);
        }
    }

    async fn finish_rollback(&self) {
        let mut routes = self.routes.lock().await;
        routes.local = None;
        routes.returning = None;
        for peer in routes.peers.values_mut() {
            // [ag] Reattach only clients that used a private writer.
            if peer.owns_successor_chat
                && let Some(token) = &peer.disconnect
            {
                token.cancel();
            }
            peer.owns_successor_chat = false;
            peer.bridge = Arc::default();
        }
        tracing::info!(owner = %version(), "Finished daemon rollback");
    }

    pub(super) async fn run(
        mut self,
        processor: Arc<MessageProcessor>,
        target: String,
        started: oneshot::Sender<()>,
        ready: oneshot::Sender<()>,
        confirm: oneshot::Receiver<()>,
    ) -> bool {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        let successor = match bridge::verify(&self.path, &target).await {
            Ok(process) => process,
            Err(error) => {
                tracing::warn!(%target, "Cannot verify the successor: {error:#}");
                return false;
            }
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        if bridge::command(&self.path, "transfer:version".to_owned())
            .await
            .as_ref()
            .ok()
            != Some(&target)
        {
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
        // [ag] Older successors only understand one root per transfer.
        #[cfg(unix)]
        {
            match self.command(Command::BeginMigration).await {
                Ok(reply) if reply == "live/v1" => self.live = true,
                Ok(reply) if reply == "failed" => {
                    tracing::info!("Using single-chat handoff with an older daemon")
                }
                other => {
                    tracing::warn!(?other, "Could not negotiate live migration");
                    return false;
                }
            }
        }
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
                tracing::warn!(source = %version(), %target, "Cannot finish the daemon update: {error:#}");
                drop(pause);
                self.restore_local(&processor).await;
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                self.wait_for_release(&successor, &target).await;
                self.finish_rollback().await;
                false
            }
        }
    }
}
