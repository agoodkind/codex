//! [ag] The public daemon keeps serving the current writer across updater restarts.
use super::Router;
use super::Successor;
use super::bridge;
use super::successor::Command;
use super::successor::Epoch;
use super::transfer::Transfer;
use crate::message_processor::MessageProcessor;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_protocol::ThreadId;
use serde_json::json;
use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Recovery {
    #[cfg(unix)]
    pub(super) supports_candidates: bool,
    pub(super) moved: HashSet<ThreadId>,
    pub(super) recovering: bool,
    pub(super) reverse: bool,
    pub(super) reverse_target: Option<std::path::PathBuf>,
    pub(super) returning: bool,
    returning_trees: std::collections::HashMap<ThreadId, Vec<ThreadId>>,
    loading: HashSet<ThreadId>,
    reconnects: u64,
    pub(super) epoch: Option<Epoch>,
    started: Option<tokio::time::Instant>,
    failure: Option<String>,
    first_failure: Option<String>,
    stages: std::collections::HashMap<ThreadId, String>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    monitor: Option<tokio_util::task::AbortOnDropHandle<()>>,
    busy: bool,
    #[cfg(unix)]
    mirror: Option<codex_app_server_transport::LaunchEnvironmentMirror>,
}

impl Recovery {
    pub(super) fn loading(&self, id: ThreadId) -> bool {
        self.loading.contains(&id)
    }

    pub(super) fn begin_return(&mut self, root: ThreadId, ids: impl Iterator<Item = ThreadId>) {
        self.returning_trees.entry(root).or_insert_with(|| {
            let members: Vec<_> = ids.collect();
            self.loading.extend(members.iter().copied());
            members
        });
    }

    pub(super) fn end_return(&mut self, root: ThreadId) -> Option<Vec<ThreadId>> {
        let members = self.returning_trees.remove(&root)?;
        for member in &members {
            self.loading.remove(member);
        }
        Some(members)
    }

    fn update_id(&self) -> Option<String> {
        let Epoch { source, target, .. } = self.epoch?;
        Some(if self.reverse {
            format!("{target}-{source}")
        } else {
            format!("{source}-{target}")
        })
    }
    fn elapsed(&self) -> u128 {
        self.started
            .map(|start| start.elapsed().as_millis())
            .unwrap_or_default()
    }
}

impl Router {
    // A new terminal may have missed every status notification.
    pub(super) async fn updating(
        &self,
        id: super::ConnectionId,
        request: codex_app_server_protocol::RequestId,
        thread: ThreadId,
        lost_connection: bool,
    ) -> bool {
        let (writer, update) = {
            let mut routes = self.routes.lock().await;
            let Some(update) = routes.recovery.update_id() else {
                return false;
            };
            let Some(peer) = routes.peers.get_mut(&id) else {
                return false;
            };
            if lost_connection {
                peer.bridge = Arc::default();
            }
            (peer.writer.clone(), update)
        };
        let mut error = crate::error_code::invalid_request(
            "Codex is reconnecting to the daemon that owns this conversation.",
        );
        error.data = Some(json!({"reason":"serverUpdating", "threadId":thread, "updateId":update}));
        let reply = super::JSONRPCMessage::Error(codex_app_server_protocol::JSONRPCError {
            id: request,
            error,
        });
        let outgoing = codex_app_server_transport::OutgoingMessage::Forwarded(Box::new(reply));
        self.record_chat("reconnecting", thread, None).await;
        writer
            .try_send(super::QueuedOutgoingMessage::new(outgoing))
            .is_ok()
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) async fn monitor_owner(&self, processor: std::sync::Weak<MessageProcessor>) {
        let Some(process) = self.peer.clone() else {
            return;
        };
        let Some(epoch) = self.epoch else {
            return;
        };
        let routes = Arc::downgrade(&self.routes);
        let active = self.active.clone();
        let incoming = self.incoming.clone();
        let monitor = tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let exited = matches!(process.running().await, Ok(false));
                let Some(shared) = routes.upgrade() else {
                    return;
                };
                let mut routes = shared.lock().await;
                if routes.recovery.epoch != Some(epoch) || !routes.recovery.recovering {
                    return;
                }
                if !exited {
                    continue;
                }
                tracing::error!(
                    owner = epoch.target,
                    "The daemon exited while serving transferred conversations"
                );
                routes.recovery.returning = false;
                drop(routes);
                let Some(processor) = processor.upgrade() else {
                    return;
                };
                // A peer can exit after loading a returning tree but before resuming it.
                if incoming.resume_loaded(&processor).await.is_err() {
                    tracing::error!("Cannot resume a suspended chat after peer exit");
                }
                incoming.finish_return().await;
                let mut routes = shared.lock().await;
                if routes.recovery.epoch != Some(epoch) {
                    return;
                }
                active.store(false, Ordering::Release);
                routes.local = None;
                routes.live = false;
                routes.recovery = Recovery::default();
                for peer in routes.peers.values_mut() {
                    if peer.owns_successor_chat
                        && let Some(token) = &peer.disconnect
                    {
                        token.cancel();
                    }
                    peer.owns_successor_chat = false;
                    peer.bridge = Arc::default();
                }
                return;
            }
        });
        self.routes.lock().await.recovery.monitor =
            Some(tokio_util::task::AbortOnDropHandle::new(monitor));
    }

    pub(super) async fn negotiate(&mut self, processor: &MessageProcessor) -> Result<()> {
        let reply = bridge::command(&self.path, "transfer:identity".into()).await?;
        if reply == "failed" {
            return Ok(());
        }
        let target = reply.parse::<u32>()?;
        #[cfg(unix)]
        {
            self.cutover = !self.reverse
                && bridge::command(&self.path, "transfer:cutover".into()).await? == "cutover/v1";
        }
        #[cfg(unix)]
        let supports_candidates = self.cutover
            && !Self::pull_recovery_enabled(processor)
            && bridge::command(&self.path, "transfer:fallback".into()).await? == "fallback/v1";
        self.live_command_reviews = bridge::command(&self.path, "transfer:commandReviews".into())
            .await?
            == "commandReviews/v1";
        self.live_permissions =
            bridge::command(&self.path, "transfer:permissions".into()).await? == "permissions/v1";
        self.live_questions =
            bridge::command(&self.path, "transfer:questions".into()).await? == "question/v1";
        let mut routes = self.routes.lock().await;
        let state = &mut routes.recovery;
        if let Some(previous) = state.epoch {
            ensure!(
                previous.target == target,
                "The handoff recipient changed during recovery"
            );
        }
        let epoch = Epoch {
            source: std::process::id(),
            target,
            generation: state.epoch.map_or(1, |epoch| epoch.generation + 1),
        };
        state.started.get_or_insert_with(tokio::time::Instant::now);
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            state.monitor = None;
        }
        state.stages.clear();
        state.reconnects = 0;
        state.epoch = Some(epoch);
        #[cfg(unix)]
        {
            state.supports_candidates = supports_candidates;
        }
        state.reverse = self.reverse;
        state.reverse_target = self.reverse.then(|| self.path.clone());
        state.recovering = false;
        self.epoch = Some(epoch);
        Ok(())
    }

    pub(super) fn encode(&self, command: &Command) -> Result<String> {
        if let Some(epoch) = self.epoch {
            Ok(format!(
                "transfer:v2:{}",
                serde_json::to_string(&(epoch, command))?
            ))
        } else {
            Ok(format!("transfer:{}", serde_json::to_string(command)?))
        }
    }

    pub(super) async fn record_chat(&self, phase: &str, id: ThreadId, turn: Option<&str>) {
        self.event(phase, Some(id), turn, None).await;
    }
    pub(super) async fn record(&self, phase: &str, chat: Option<&Transfer>, failure: Option<&str>) {
        self.event(
            phase,
            chat.map(|t| t.id),
            chat.and_then(|t| t.turn_id.as_deref()),
            failure,
        )
        .await;
    }
    async fn event(
        &self,
        phase: &str,
        id: Option<ThreadId>,
        turn: Option<&str>,
        failure: Option<&str>,
    ) {
        let mut routes = self.routes.lock().await;
        let state = &mut routes.recovery;
        let mut count = 1;
        let previous = if phase == "reconnecting" {
            state.reconnects = state.reconnects.saturating_add(1);
            count = state.reconnects;
            if !count.is_power_of_two() {
                return;
            }
            None
        } else if let Some(id) = id {
            if matches!(
                phase,
                "preparing" | "released" | "loaded" | "checkingOwnership"
            ) {
                state.stages.insert(id, phase.to_owned())
            } else {
                state.stages.remove(&id)
            }
        } else {
            None
        };
        let event = json!({
            "timestampMs": chrono::Utc::now().timestamp_millis(), "elapsedMs": state.elapsed(),
            "updateId":state.update_id(), "generation":state.epoch.map(|e|e.generation),
            "processPid":std::process::id(), "release":codex_build_info::runtime_version().to_owned(), "reverse":state.reverse,
            "previousStage":previous, "stage":phase, "occurrences":count, "threadId":id, "turnId":turn, "failure":failure,
        });
        drop(routes);
        if let Err(error) =
            codex_app_server_daemon::stderr_writer().write_all(format!("{event}\n").as_bytes())
        {
            tracing::error!(%error, "Cannot record handoff event");
        }
    }

    pub(super) async fn failure(&self, error: &anyhow::Error) {
        // The transport and tool error chains can contain credentials or client data.
        let reason = if let Some(io) = error.downcast_ref::<std::io::Error>() {
            format!("I/O failure ({:?})", io.kind())
        } else {
            let message = error.to_string();
            match message.as_str() {
                "The updater canceled the handoff"
                | "The updater disconnected"
                | "The updater disconnected before confirmation"
                | "The updater disconnected before promotion"
                | "A conversation opened on the retiring server"
                | "Thread creation stopped during handoff"
                | "The handoff recipient changed during recovery"
                | "The standby did not release all chats" => message,
                _ if message.starts_with("Cannot load conversation ") => {
                    "Could not load the conversation".into()
                }
                _ if message.starts_with("Cannot continue conversation ") => {
                    "Could not resume the conversation".into()
                }
                _ if error.is::<tokio::time::error::Elapsed>() => "Daemon request timed out".into(),
                _ => "Could not complete the handoff operation".into(),
            }
        };
        let mut routes = self.routes.lock().await;
        if routes.recovery.failure.as_ref() == Some(&reason) {
            return;
        }
        routes
            .recovery
            .first_failure
            .get_or_insert_with(|| reason.clone());
        routes.recovery.failure = Some(reason.clone());
        drop(routes);
        self.record("failed", None, Some(&reason)).await;
    }

    async fn diagnostics(&self, processor: &MessageProcessor) -> String {
        let local = processor
            .thread_processor
            .thread_manager
            .list_thread_ids()
            .await;
        let inspect = self
            .routes
            .lock()
            .await
            .recovery
            .epoch
            .is_some_and(|e| e.source == std::process::id());
        let remote = if inspect {
            match bridge::command(&self.path, "transfer:inventory".into()).await {
                Ok(result) => serde_json::from_str::<Vec<ThreadId>>(&result).ok(),
                Err(_) => None,
            }
        } else {
            None
        };
        let routes = self.routes.lock().await;
        let state = &routes.recovery;
        let phase = if state.returning {
            "reverting"
        } else if state.recovering {
            "recovering"
        } else if routes.local.is_some() {
            "routing"
        } else {
            "idle"
        };
        json!({
            "pullRecovery":cfg!(any(target_os = "macos", target_os = "linux")),
            "updateId":state.update_id(), "phase":phase, "elapsedMs":state.elapsed(),
            "local":local.len(), "running": remote.as_ref().map(Vec::len),
            "transferring":routes.transferring.len(),
            "recovering":if state.recovering {remote.as_ref().map(Vec::len)} else {Some(0)},
            "remoteThreads":remote,
            "pendingThreads":routes.transferring.keys().collect::<Vec<_>>(),
            "firstFailure":state.first_failure,
            "lastFailure":state.failure,
        })
        .to_string()
    }

    pub(super) async fn resolve_release(
        &self,
        id: ThreadId,
        resume_attempted: bool,
    ) -> Result<String> {
        let mut delay = Duration::from_millis(250);
        for attempt in 1..=4 {
            match self.command(Command::Discard(id)).await {
                Ok(reply) if reply == "running" || reply == "released" => return Ok(reply),
                result if self.epoch.is_none() => return result,
                _ => {
                    if attempt == 1 {
                        self.record_chat("checkingOwnership", id, None).await;
                    }
                    #[cfg(any(target_os = "macos", target_os = "linux"))]
                    if let Some(process) = &self.peer
                        && matches!(process.running().await, Ok(false))
                    {
                        if !resume_attempted {
                            return Ok("released".into());
                        }
                        self.record_chat("interruptedAfterResume", id, None).await;
                        anyhow::bail!("The writer exited before confirming ownership of {id}");
                    }
                    if attempt < 4 {
                        tokio::time::sleep(delay).await;
                        delay *= 2;
                    }
                }
            }
        }
        self.record_chat("ownershipUnconfirmed", id, None).await;
        anyhow::bail!("Cannot confirm handoff ownership after four attempts")
    }

    #[cfg(unix)]
    pub(super) async fn mirror(&self) -> Result<()> {
        if self.routes.lock().await.recovery.mirror.is_none() {
            let mirror = codex_app_server_transport::mirror_launch_environment(&self.path).await?;
            self.routes.lock().await.recovery.mirror = Some(mirror);
        }
        Ok(())
    }

    // While returning a tree, the original public connections already exist.
    // Reattach those subscriptions before the first resumed agent can emit output.
    async fn receive_return(
        &self,
        processor: &MessageProcessor,
        successor: &Successor,
        command: &str,
    ) -> Result<String> {
        let (epoch, operation): (Epoch, Command) =
            serde_json::from_str(command.trim_start_matches("transfer:v2:"))?;
        {
            let mut routes = self.routes.lock().await;
            ensure!(
                routes.recovery.returning
                    && routes
                        .recovery
                        .epoch
                        .is_some_and(|e| e.target == epoch.source),
                "Unexpected reverse handoff"
            );
            if let Command::Load(transfer) = &operation {
                routes
                    .recovery
                    .begin_return(transfer.id, transfer.members().map(|t| t.id));
            }
        }
        let root = match &operation {
            Command::Load(transfer) => transfer.id,
            Command::Resume(id) | Command::Discard(id) | Command::Status(id) => *id,
            Command::BeginMigration => anyhow::bail!("Unexpected reverse negotiation"),
        };
        let response = successor.command(processor, command).await;
        if let Command::Load(transfer) = operation
            && response == "loaded"
        {
            for member in transfer.members() {
                let clients = {
                    let routes = self.routes.lock().await;
                    routes
                        .peers
                        .iter()
                        .filter_map(|(id, peer)| {
                            peer.bridge
                                .get()
                                .is_some_and(|bridge| bridge.subscribed(member.id))
                                .then_some(*id)
                        })
                        .collect()
                };
                processor
                    .try_attach_thread_listener(member.id, clients)
                    .await;
            }
        }
        self.routes.lock().await.return_result(root, &response);
        Ok(response)
    }

    async fn reverse(
        mut self,
        processor: &Arc<MessageProcessor>,
        public: std::path::PathBuf,
    ) -> Result<()> {
        self.path = public;
        self.reverse = true;
        self.live = true;
        let version = bridge::command(&self.path, "transfer:version".into()).await?;
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            self.peer = Some(Arc::new(bridge::verify(&self.path, &version).await?));
        }
        self.negotiate(processor).await?;
        let _pause = processor
            .turn_admission
            .pause_for_handoff()
            .context("Standby is busy")?;
        let (started, _accepted) = oneshot::channel();
        let (ready, drained) = oneshot::channel();
        let (confirm, confirmed) = oneshot::channel();

        let (result, _) = tokio::join!(
            self.transfer_chats(processor, &version, started, ready, confirmed),
            async {
                if drained.await.is_ok() {
                    let _ = confirm.send(());
                }
            }
        );
        if let Err(error) = result {
            self.failure(&error).await;
            self.rollback(processor).await;
            return Err(error);
        }
        self.record("returned", None, None).await;
        Ok(())
    }

    async fn revert(&self) -> Result<()> {
        {
            let mut routes = self.routes.lock().await;
            if routes.local.is_none() {
                return Ok(());
            }
            routes.recovery.returning = true;
        }
        self.record("reverting", None, None).await;
        let reply = bridge::ownership(&self.path, "transfer:reverse".into()).await?;
        if reply == "failed" {
            self.routes.lock().await.recovery.returning = false;
        }
        ensure!(reply == "reverted", "The standby did not release all chats");
        self.record("reverted", None, None).await;
        self.clear_routes().await;
        Ok(())
    }

    pub(super) async fn clear_routes(&self) {
        let mut routes = self.routes.lock().await;
        self.active.store(false, Ordering::Release);
        routes.local = None;
        routes.live = false;
        routes.recovery = Recovery::default();
        for peer in routes.peers.values_mut() {
            peer.owns_successor_chat = false;
            peer.bridge = Arc::default();
        }
    }

    pub(crate) async fn control(
        &self,
        processor: &Arc<MessageProcessor>,
        standby: bool,
        public: std::path::PathBuf,
        command: &str,
    ) -> String {
        let successor = &self.incoming;
        #[cfg(unix)]
        if let Some(id) = command.strip_prefix("transfer:answer:") {
            return if super::question::receive(&processor.thread_processor.outgoing, id)
                .await
                .is_ok()
            {
                "accepted".into()
            } else {
                "failed".into()
            };
        }
        #[cfg(unix)]
        if let Some(ticket) = command.strip_prefix("transfer:checkpoint:")
            && standby
        {
            return self.receive_checkpoint(ticket).await;
        }
        #[cfg(unix)]
        if standby && let Some(ticket) = command.strip_prefix("transfer:candidates:") {
            return match self.receive_candidates(ticket).await {
                Ok(()) => "staged".into(),
                Err(error) => {
                    tracing::warn!(%error, "Could not receive active turn records");
                    "failed".into()
                }
            };
        }
        #[cfg(unix)]
        if standby && let Some(update) = command.strip_prefix("transfer:interrupted:") {
            return match self.mark_interruption(update).await {
                Ok(()) => "recorded".into(),
                Err(_) => "failed".into(),
            };
        }
        #[cfg(unix)]
        if !standby && let Some(update) = command.strip_prefix("transfer:protect:") {
            let epoch = {
                let routes = self.routes.lock().await;
                let state = &routes.recovery;
                if state.reverse
                    || !state.supports_candidates
                    || state.update_id().as_deref() != Some(update)
                {
                    return "failed".into();
                }
                state.epoch
            };
            let Some(epoch) = epoch else {
                return "failed".into();
            };
            if !processor.turn_admission.reserve_retirement() {
                return "busy".into();
            }
            return match self.stage_candidates(processor, epoch, true).await {
                Ok(()) => "protected".into(),
                Err(error) => {
                    tracing::warn!(%error, "Could not confirm recovery before retirement");
                    "failed".into()
                }
            };
        }
        #[cfg(unix)]
        if let Some(update) = command.strip_prefix("transfer:retire:")
            && !standby
            && self.routes.lock().await.recovery.update_id().as_deref() == Some(update)
        {
            processor.turn_admission.begin_drain();
            if self.routes.lock().await.recovery.supports_candidates
                && !matches!(bridge::command(&self.path, format!("transfer:interrupted:{update}")).await, Ok(reply) if reply == "recorded")
            {
                tracing::warn!("Could not record the daemon interruption time");
            }
            let manager = &processor.thread_processor.thread_manager;
            futures::future::join_all(manager.list_thread_ids().await.into_iter().map(
                |id| async move {
                    if let Ok(thread) = manager.get_thread(id).await {
                        thread.retire_terminals_for_update().await;
                    }
                },
            ))
            .await;
            return "retired".into();
        }
        match command {
            #[cfg(unix)]
            "transfer:fallback" => "fallback/v1".into(),
            #[cfg(unix)]
            "transfer:cutover" if standby => "cutover/v1".into(),
            #[cfg(unix)]
            "transfer:counts" if standby => self.cutover_counts(processor).await,
            "transfer:version" => codex_build_info::runtime_version().to_owned(),
            "transfer:identity" => std::process::id().to_string(),
            "transfer:questions" => "question/v1".into(),
            "transfer:permissions" => "permissions/v1".into(),
            "transfer:commandReviews" => "commandReviews/v1".into(),
            "transfer:recovery" => "live/v2".into(),
            "transfer:diagnostics" => self.diagnostics(processor).await,
            "transfer:inventory" if standby => json!(
                processor
                    .thread_processor
                    .thread_manager
                    .list_thread_ids()
                    .await
            )
            .to_string(),
            "transfer:revert" | "transfer:reverse"
                if standby == (command == "transfer:reverse") =>
            {
                {
                    let mut routes = self.routes.lock().await;
                    if routes.recovery.busy {
                        return "busy".into();
                    }
                    routes.recovery.busy = true;
                }
                let result = if standby {
                    match successor.resume_loaded(processor).await {
                        Ok(()) => self.clone().reverse(processor, public).await,
                        Err(error) => Err(error),
                    }
                } else {
                    let result = self.revert().await;
                    if result.is_ok() {
                        successor.finish_return().await;
                    }
                    result
                };
                self.routes.lock().await.recovery.busy = false;
                match result {
                    Ok(()) => "reverted".into(),
                    Err(error) => {
                        self.failure(&error).await;
                        "failed".into()
                    }
                }
            }
            _ if standby => successor.command(processor, command).await,
            _ if command.starts_with("transfer:v2:") => {
                match self.receive_return(processor, successor, command).await {
                    Ok(reply) => reply,
                    Err(error) => {
                        self.failure(&error).await;
                        "failed".into()
                    }
                }
            }
            _ => "failed".into(),
        }
    }
}
