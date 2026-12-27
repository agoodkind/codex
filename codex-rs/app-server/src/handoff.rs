//! [ag] Keep the public connection while each conversation changes servers.

mod bridge;
mod coordination;
#[cfg(unix)]
mod cutover;
#[cfg(unix)]
mod fallback;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) use fallback::offline::TurnRecovery;
mod pending;
pub(crate) mod question;
pub(super) use pending::MAX_REQUESTS;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod recovery;
mod successor;
#[cfg(test)]
mod tests;
mod transfer;

use crate::message_processor::MessageProcessor;
use crate::turn_admission::ChatRequest;
use crate::turn_admission::TurnAdmission;
use crate::turn_admission::TurnPermit;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::ServerNotification;
use codex_app_server_protocol::ThreadServerChangedNotification;
use codex_app_server_transport::ConnectionId;
use codex_app_server_transport::QueuedOutgoingMessage;
use codex_protocol::ThreadId;
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use pending::Buffered;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
use std::time::Duration;
use successor::Command;
use successor::Epoch;
pub(super) use successor::Successor;
use tokio::sync::Mutex;
use tokio::sync::OnceCell;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

// [ag] Only temporary conversations restored in memory support reattachment.
pub(crate) struct MigratedTemporary;

struct Peer {
    writer: mpsc::Sender<QueuedOutgoingMessage>,
    disconnect: Option<CancellationToken>,
    initialize: Option<JSONRPCRequest>,
    bridge: Arc<OnceCell<bridge::Bridge>>,
    owns_successor_chat: bool,
}

type Pending = Vec<Buffered>;

// [ag] A local request owns the chat until its queued handler completes.
pub(super) enum Dispatch {
    Local(Option<TurnPermit>),
    Handled,
}

#[derive(Default)]
struct Routes {
    peers: HashMap<ConnectionId, Peer>,
    local: Option<HashSet<ThreadId>>,
    // [ag] During rollback, start new chats here and keep serving existing writers.
    returning: Option<HashSet<ThreadId>>,
    live: bool,
    recovery: coordination::Recovery,
    restore: Vec<(transfer::Transfer, Vec<ConnectionId>)>,
    transferring: HashMap<ThreadId, Pending>,
    budget: pending::Budget,
}

#[derive(Clone)]
pub(super) struct Router {
    path: PathBuf,
    live: bool,
    #[cfg(unix)]
    cutover: bool,
    #[cfg(unix)]
    checkpoint: Arc<Mutex<Option<cutover::Checkpoint>>>,
    #[cfg(unix)]
    candidates: Arc<Mutex<Option<fallback::Candidates>>>,
    live_questions: bool,
    live_permissions: bool,
    live_command_reviews: bool,
    epoch: Option<Epoch>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    peer: Option<Arc<codex_app_server_daemon::SuccessorProcess>>,
    reverse: bool,
    replay: mpsc::Sender<Buffered>,
    active: Arc<AtomicBool>,
    pub(super) incoming: Successor,
    routes: Arc<Mutex<Routes>>,
}

fn thread_id(request: &JSONRPCRequest) -> Option<ThreadId> {
    let params = request.params.as_ref()?;
    // [ag] A fork by path ignores the supplied parent ID.
    if request.method == "thread/fork"
        && params
            .get("path")
            .and_then(|path| path.as_str())
            .is_some_and(|path| !path.is_empty())
    {
        return None;
    }
    let value = params.get("threadId").or_else(|| params.get("thread_id"))?;
    ThreadId::from_string(value.as_str()?).ok()
}

#[derive(Debug, PartialEq)]
enum Destination {
    Local,
    Successor,
    Buffered,
    Full,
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
    // A reply for one tree cannot commit other trees that have only loaded.
    fn return_result(&mut self, root: ThreadId, reply: &str) {
        if matches!(reply, "running" | "released")
            && let Some(members) = self.recovery.end_return(root)
            && reply == "running"
        {
            for id in members {
                self.local.get_or_insert_default().insert(id);
                self.recovery.moved.remove(&id);
            }
        }
    }

    fn destination(&mut self, client: ConnectionId, message: &JSONRPCMessage) -> Destination {
        let Some(local) = self.local.as_ref() else {
            return Destination::Local;
        };
        let target = match message {
            JSONRPCMessage::Request(request) => thread_id(request),
            _ => question::destination(message),
        };
        if let Some(id) = target {
            if let Some(pending) = self.transferring.get_mut(&id) {
                let Some(entry) = self.budget.reserve(client, message) else {
                    return Destination::Full;
                };
                pending.push(entry);
                return Destination::Buffered;
            }
            if let Some(returning) = &self.returning {
                return returning.contains(&id).into();
            }
            // [ag] The successor can persist follow-ups before the old writer
            // finishes. Steering and answers still target the running operation.
            if self.live
                && !self.recovery.returning
                && !self.recovery.reverse
                && let JSONRPCMessage::Request(request) = message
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
            if self.recovery.reverse {
                return self.recovery.moved.contains(&id).into();
            }
            return (!local.contains(&id)).into();
        }
        let JSONRPCMessage::Request(request) = message else {
            return bridge::for_successor(message).into();
        };
        if self.returning.is_some() || self.recovery.returning || self.recovery.reverse {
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
    pub(super) fn new(path: PathBuf, replay: mpsc::Sender<Buffered>) -> Self {
        Self {
            path,
            live: false,
            #[cfg(unix)]
            cutover: false,
            #[cfg(unix)]
            checkpoint: Arc::default(),
            #[cfg(unix)]
            candidates: Arc::default(),
            live_questions: false,
            live_permissions: false,
            live_command_reviews: false,
            epoch: None,
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            peer: None,
            reverse: false,
            replay,
            active: Arc::default(),
            incoming: Successor::default(),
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
        let mut routes = self.routes.lock().await;
        routes.peers.remove(&id);
        for batch in routes.transferring.values_mut() {
            batch.retain(|entry| {
                entry.client != id || question::destination(&entry.message()).is_some()
            });
        }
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
        let (cell, initialize, writer, path) = {
            let routes = self.routes.lock().await;
            let peer = routes.peers.get(&id).context("The client disconnected")?;
            (
                peer.bridge.clone(),
                peer.initialize
                    .clone()
                    .context("The client did not initialize")?,
                peer.writer.clone(),
                routes
                    .recovery
                    .reverse_target
                    .clone()
                    .unwrap_or_else(|| self.path.clone()),
            )
        };
        cell.get_or_try_init(|| {
            bridge::connect(&path, initialize, writer, Arc::downgrade(&self.routes))
        })
        .await
        .cloned()
    }

    async fn send(&self, id: ConnectionId, message: JSONRPCMessage) {
        let resume = match &message {
            JSONRPCMessage::Request(request) if request.method == "thread/resume" => {
                thread_id(request).map(|thread| (request.id.clone(), thread))
            }
            _ => None,
        };
        let result = async { self.bridge(id).await?.send(message).await }.await;
        if result.is_err() {
            if let Some((request, thread)) = resume
                && self.updating(id, request, thread, true).await
            {
                return;
            }
            tracing::warn!("Cannot forward the client request to the current owner");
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

    pub(super) async fn route_request(
        &self,
        processor: &MessageProcessor,
        id: ConnectionId,
        message: &JSONRPCMessage,
    ) -> Dispatch {
        if !self.active.load(Ordering::Acquire) && !processor.turn_admission.rolling() {
            return Dispatch::Local(None);
        }
        // An active local turn can start another agent while the updater reconnects.
        if let JSONRPCMessage::Request(request) = message
            && let Some(thread) = thread_id(request)
        {
            let unknown = {
                let routes = self.routes.lock().await;
                !routes.recovery.loading(thread)
                    && !routes.recovery.reverse
                    && routes
                        .local
                        .as_ref()
                        .is_some_and(|local| !local.contains(&thread))
                    && !routes.transferring.contains_key(&thread)
            };
            if unknown
                && processor
                    .thread_processor
                    .thread_manager
                    .get_thread(thread)
                    .await
                    .is_ok()
            {
                let mut routes = self.routes.lock().await;
                if !routes.recovery.loading(thread)
                    && !routes.transferring.contains_key(&thread)
                    && let Some(local) = &mut routes.local
                {
                    local.insert(thread);
                    if processor.turn_admission.rolling() {
                        processor.turn_admission.allow_local([thread]);
                    }
                }
            }
        }
        self.route(&processor.turn_admission, id, message).await
    }

    async fn route(
        &self,
        admission: &TurnAdmission,
        id: ConnectionId,
        message: &JSONRPCMessage,
    ) -> Dispatch {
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
                return Dispatch::Handled;
            }
        }
        let choice = {
            let mut routes = self.routes.lock().await;
            let choice = routes.destination(id, message);
            if choice == Destination::Local {
                // [ag] Reserve the writer under the same lock as reserve_tree. A request
                // that loses this race already belongs in the transfer buffer.
                let permit = match message {
                    JSONRPCMessage::Request(request) => thread_id(request).and_then(|thread| {
                        let kind = if request.method == "turn/start" {
                            ChatRequest::Start
                        } else {
                            ChatRequest::Continue
                        };
                        admission.admit_routed(thread, kind)
                    }),
                    _ => question::destination(message)
                        .and_then(|thread| admission.admit_routed(thread, ChatRequest::Continue)),
                };
                return Dispatch::Local(permit);
            }
            choice
        };
        match choice {
            Destination::Local => unreachable!(),
            Destination::Successor => {
                if let Some(peer) = self.routes.lock().await.peers.get_mut(&id) {
                    peer.owns_successor_chat = true;
                }
                self.send(id, message.clone()).await;
                Dispatch::Handled
            }
            Destination::Queue => {
                self.send(id, message.clone()).await;
                Dispatch::Handled
            }
            Destination::Buffered => Dispatch::Handled,
            Destination::Full => {
                if question::destination(message).is_some() {
                    self.disconnect(id).await;
                } else if let JSONRPCMessage::Request(request) = message
                    && let Some(thread) = thread_id(request)
                    && !self.updating(id, request.id.clone(), thread, false).await
                {
                    self.disconnect(id).await;
                }
                Dispatch::Handled
            }
        }
    }

    async fn command(&self, command: Command) -> Result<String> {
        let encoded = self.encode(&command)?;
        let result = bridge::command(&self.path, encoded).await;
        if !self.live || result.is_ok() {
            return result;
        }
        // [ag] A missing receipt cannot authorize a second turn or a second writer.
        let id = match &command {
            Command::Load(transfer) => transfer.id,
            Command::Resume(id) | Command::Discard(id) => *id,
            _ => return result,
        };
        let query = self.encode(&Command::Status(id))?;
        let state = bridge::command(&self.path, query).await?;
        if matches!(command, Command::Discard(_)) && matches!(state.as_str(), "waiting" | "loaded")
        {
            let discard = self.encode(&command)?;
            return bridge::command(&self.path, discard).await;
        }
        Ok(state)
    }

    async fn adopt(
        &self,
        transfer: &transfer::Transfer,
        clients: &[ConnectionId],
        resume_attempted: &mut bool,
    ) -> Result<()> {
        let id = transfer.id;
        #[cfg(unix)]
        transfer.send_snapshots(&self.path).await?;
        ensure!(
            self.command(Command::Load(Box::new(transfer.clone())))
                .await?
                == "loaded",
            "Cannot load conversation {id}"
        );
        self.record("loaded", Some(transfer), None).await;
        for member in transfer.members() {
            if self.reverse {
                break;
            }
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
        *resume_attempted = true;
        ensure!(
            self.command(Command::Resume(id)).await? == "running",
            "Cannot continue conversation {id}"
        );
        Ok(())
    }

    async fn finish(&self, id: ThreadId) -> Result<()> {
        // Flush older requests first, including a resume submitted during the change.
        loop {
            let batch = {
                let mut routes = self.routes.lock().await;
                let Some(pending) = routes.transferring.get_mut(&id) else {
                    return Ok(());
                };
                if pending.is_empty() {
                    routes.transferring.remove(&id);
                    if routes.recovery.reverse {
                        routes.recovery.moved.insert(id);
                    }
                    if let Some(local) = &mut routes.local {
                        local.remove(&id);
                    }
                    return Ok(());
                }
                std::mem::take(pending)
            };
            for entry in batch {
                let message = entry.message();
                #[cfg(unix)]
                if question::destination(&message).is_some() {
                    question::forward(&self.path, &message).await?;
                    continue;
                }
                self.send(entry.client, message).await;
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

    async fn defer(
        &self,
        admission: &crate::turn_admission::TurnAdmission,
        id: ThreadId,
        outgoing: &crate::outgoing_message::OutgoingMessageSender,
    ) {
        let pending = self.routes.lock().await.transferring.remove(&id);
        if let Some(pending) = pending {
            admission.allow_local([id]);
            self.replay_local(pending, outgoing).await;
        }
    }

    async fn replay_local(
        &self,
        pending: Pending,
        outgoing: &crate::outgoing_message::OutgoingMessageSender,
    ) {
        for entry in pending {
            if question::deliver(outgoing, entry.message()).await {
                continue;
            }
            // Each entry reserves a slot until the transport dequeues it.
            if self.replay.try_send(entry).is_err() {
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
        self.record_chat("preparing", id, None).await;
        Self::notice(
            processor,
            &clients,
            id,
            codex_build_info::runtime_version().to_owned(),
            true,
            false,
        )
        .await;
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
                    self.record_chat("closed", id, None).await;
                    self.finish(id).await?;
                    tracing::info!(%id, elapsed_ms = started.elapsed().as_millis(), "Released closed chat");
                    return Ok(());
                }
                transfer::Release::Ready(transfer) => {
                    self.record("released", Some(&transfer), None).await;
                    let mut resume_attempted = false;
                    if let Err(error) = self.adopt(&transfer, &clients, &mut resume_attempted).await
                    {
                        self.failure(&error).await;
                        // A lost commit reply does not grant permission to repeat the turn.
                        match self.resolve_release(id, resume_attempted).await?.as_str() {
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
                        self.finish(member.id).await?;
                    }
                    self.record("running", Some(&transfer), None).await;
                    tracing::info!(%id, owner = target, elapsed_ms = started.elapsed().as_millis(), "Transferred chat");
                    return Ok(());
                }
            };
            self.defer(
                &processor.turn_admission,
                id,
                &processor.thread_processor.outgoing,
            )
            .await;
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
            self.active.store(true, Ordering::Release);
        }
        self.record("routing", None, None).await;
        processor.thread_processor.outgoing.set_retiring(true);
        started
            .send(())
            .map_err(|_| anyhow::anyhow!("The updater disconnected"))?;
        #[cfg(unix)]
        if self.cutover {
            if let Some(epoch) = self.epoch
                && self.routes.lock().await.recovery.supports_candidates
                && let Err(error) = self.stage_candidates(processor, epoch, false).await
            {
                tracing::warn!(%error, "Could not stage active turns before transfer");
            }
            self.stage_checkpoint(processor).await;
        }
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
        #[cfg(unix)]
        let refresh = async {
            while self.cutover {
                tokio::time::sleep(Duration::from_millis(750)).await;
                self.stage_checkpoint(processor).await;
            }
            std::future::pending::<()>().await;
        };
        #[cfg(not(unix))]
        let refresh = std::future::pending::<()>();
        tokio::pin!(refresh);
        // Once a writer closes, finish adopting that conversation before returning an error.
        while !transfers.is_empty() {
            let result = tokio::select! {
                () = &mut refresh => unreachable!(),
                _ = ready.closed(), if !cancel.is_cancelled() => Err(anyhow::anyhow!("The updater canceled the handoff")),
                event = created.recv(), if !cancel.is_cancelled() => match event {
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => anyhow::bail!("Thread creation stopped during handoff"),
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Ok(()),
                },
                Some(result) = transfers.next() => result,
            };
            if let Err(error) = result {
                self.failure(&error).await;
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
        self.record("ready", None, None).await;
        ready
            .send(())
            .map_err(|_| anyhow::anyhow!("The updater disconnected before promotion"))?;
        confirm
            .await
            .context("The updater disconnected before confirmation")?;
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

    async fn rollback(&self, processor: &Arc<MessageProcessor>) {
        let restore = std::mem::take(&mut self.routes.lock().await.restore);
        for (transfer, clients) in restore {
            match Self::restore(processor, &transfer, clients).await {
                Ok(()) => self.record("restored", Some(&transfer), None).await,
                Err(error) => {
                    self.record(
                        "restoreFailed",
                        Some(&transfer),
                        Some("Could not reopen the released conversation"),
                    )
                    .await;
                    tracing::error!(id=%transfer.id,"Cannot restore the released conversation: {error:#}");
                }
            }
        }
        processor.thread_processor.outgoing.set_retiring(false);
        let local = processor
            .thread_processor
            .thread_manager
            .list_thread_ids()
            .await;
        let pending = {
            let mut routes = self.routes.lock().await;
            if self.epoch.is_some() {
                // [ag] An updater disconnect does not revoke an accepted writer.
                routes.local = Some(local.iter().copied().collect());
                routes.recovery.recovering = true;
            } else {
                routes.live = false;
            }
            std::mem::take(&mut routes.transferring)
        };
        self.record("recovering", None, None).await;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        self.monitor_owner(Arc::downgrade(processor)).await;
        for id in local {
            let clients = processor
                .thread_processor
                .thread_state_manager
                .subscribed_connection_ids(id)
                .await;
            Self::notice(
                processor,
                &clients,
                id,
                codex_build_info::runtime_version().to_owned(),
                false,
                false,
            )
            .await;
        }
        for batch in pending.into_values() {
            self.replay_local(batch, &processor.thread_processor.outgoing)
                .await;
        }
    }

    async fn finish_rollback(&self) {
        let mut routes = self.routes.lock().await;
        routes.local = None;
        routes.returning = None;
        self.active.store(false, Ordering::Release);
        routes.recovery = coordination::Recovery::default();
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
        tracing::info!(owner = %codex_build_info::runtime_version(), "Finished daemon rollback");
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
            Ok(process) => {
                let process = Arc::new(process);
                self.peer = Some(process.clone());
                process
            }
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
        if self.live
            && let Err(error) = self.negotiate(&processor).await
        {
            self.failure(&error).await;
            return false;
        }
        let Some(pause) = processor.turn_admission.pause_for_handoff() else {
            return false;
        };
        #[cfg(unix)]
        if let Err(error) = self.mirror().await {
            self.failure(&error).await;
            if self.routes.lock().await.local.is_none() {
                self.finish_rollback().await;
            }
            return false;
        }
        match self
            .transfer_chats(&processor, &target, started, ready, confirm)
            .await
        {
            Ok(()) => {
                self.record("confirmed", None, None).await;
                processor.turn_admission.begin_drain();
                true
            }
            Err(error) => {
                self.failure(&error).await;
                drop(pause);
                self.rollback(&processor).await;
                if self.epoch.is_none() {
                    #[cfg(any(target_os = "macos", target_os = "linux"))]
                    self.wait_for_release(&successor, &target).await;
                    self.finish_rollback().await;
                }
                false
            }
        }
    }
}
