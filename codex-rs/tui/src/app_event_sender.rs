//! Convenience sender for app events and common outbound TUI commands.
//!
//! This wraps the raw channel so call sites can submit typed `AppCommand`s
//! without duplicating event construction or session logging behavior.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

use crate::app_command::AppCommand;
use crate::app_command::UserVerificationResponse;
use codex_app_server_protocol::CommandExecutionApprovalDecision;
use codex_app_server_protocol::FileChangeApprovalDecision;
use codex_app_server_protocol::McpServerElicitationAction;
use codex_app_server_protocol::RequestId as AppServerRequestId;
use codex_app_server_protocol::ReviewTarget;
use codex_app_server_protocol::ToolRequestUserInputResponse;
use codex_protocol::ThreadId;
use codex_protocol::request_permissions::RequestPermissionsResponse;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::mpsc::UnboundedSender;

use crate::app_event::AppEvent;
use crate::backend_id::BackendId;
use crate::backend_id::ThreadKey;
use crate::backend_id::ThreadViewId;
use crate::session_log;
use codex_app_server_protocol::ThreadServerChangedNotification;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ViewRouting {
    /// Standalone widgets emit events directly to their caller.
    Direct,
    /// Root app sender. Child widgets get a distinct address on this channel.
    App,
    View,
}

// [ag] A retained header shares the conversation's status without retaining its event channel.
#[derive(Debug)]
pub(crate) struct HeaderUpdateStatus {
    thread: ThreadKey,
    status: RequestStatus,
}

impl HeaderUpdateStatus {
    pub(crate) fn in_progress(&self) -> bool {
        self.status.updating(self.thread.backend_id)
            || self
                .status
                .threads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&self.thread)
                .is_some_and(|server| server.updating || server.retiring)
    }
}

// [ag] A request view can outlive the active pane. Do not retain its event channel.
#[derive(Clone, Debug, Default)]
pub(crate) struct RequestStatus {
    servers: Arc<Mutex<HashSet<BackendId>>>,
    threads: Arc<Mutex<HashMap<ThreadKey, ThreadServerChangedNotification>>>,
    refusals: Arc<Mutex<HashMap<ThreadKey, String>>>,
    pub(crate) connection: Option<String>,
}

impl RequestStatus {
    pub(crate) fn set_refusal(&self, key: ThreadKey, details: String) {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, details);
    }

    pub(crate) fn refusal(&self, key: ThreadKey) -> Option<String> {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    fn clear_refusals(&self, owner: BackendId) {
        self.refusals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.backend_id != owner);
    }

    pub(crate) fn assignment(&self, key: ThreadKey) -> Option<ThreadServerChangedNotification> {
        self.threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    pub(crate) fn updating(&self, owner: BackendId) -> bool {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&owner)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AppEventSender {
    channel: Arc<Mutex<UnboundedSender<AppEvent>>>,
    pub(crate) system_sleep: crate::system_sleep::SystemSleepSender,
    pub(crate) pasted_images: Arc<crate::clipboard_paste::PastedImages>,
    pub(crate) voice_only: Arc<AtomicBool>,
    // [ag] Parked views and request handlers share server assignments and update notices.
    pub(crate) request_status: RequestStatus,
    pub(crate) backend_id: Option<crate::backend_id::BackendId>,
    generation: Option<uuid::Uuid>,
    view_routing: ViewRouting,
    view: ThreadViewId,
}

impl AppEvent {
    pub(crate) fn is_allowed_from_parked_voice(&self) -> bool {
        matches!(
            self,
            AppEvent::CodexOp(
                AppCommand::RealtimeConversationStart { .. }
                    | AppCommand::RealtimeConversationStop { .. }
                    | AppCommand::RealtimeConversationSpeech { .. }
            ) | AppEvent::RealtimeWebrtcOfferCreated { .. }
                | AppEvent::RealtimeWebrtcConnected { .. }
                | AppEvent::StopRealtimeConversation { .. }
                | AppEvent::RealtimeSessionLockStopped { .. }
                | AppEvent::RealtimeSleepStopTimeout { .. }
                | AppEvent::RealtimeConversationStateChanged
                | AppEvent::BackgroundVoiceError { .. }
                | AppEvent::SyncThreadGitBranch { .. }
                | AppEvent::RefreshRateLimits { .. }
        )
    }
}

impl AppEventSender {
    pub(crate) fn new(app_event_tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            system_sleep: crate::system_sleep::SystemSleepSender::new(app_event_tx.clone()),
            channel: Arc::new(Mutex::new(app_event_tx)),
            voice_only: Arc::default(),
            pasted_images: Arc::default(),
            request_status: RequestStatus::default(),
            backend_id: None,
            generation: None,
            view_routing: ViewRouting::Direct,
            view: ThreadViewId::default(),
        }
    }

    pub(crate) fn header_update_status(&self, thread: ThreadKey) -> HeaderUpdateStatus {
        HeaderUpdateStatus {
            thread,
            status: self.request_status.clone(),
        }
    }

    pub(crate) fn set_daemon_updating(&self, owner: BackendId, updating: bool) -> bool {
        let mut servers = self
            .request_status
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if updating {
            servers.insert(owner)
        } else {
            self.request_status.clear_refusals(owner);
            servers.remove(&owner)
        }
    }

    pub(crate) fn set_thread_server(
        &self,
        key: ThreadKey,
        server: ThreadServerChangedNotification,
    ) {
        if !server.updating {
            self.request_status
                .refusals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&key);
        }
        self.request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, server);
    }

    pub(crate) fn clear_thread_servers(&self, owner: BackendId) {
        self.request_status.clear_refusals(owner);
        self.request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|key, _| key.backend_id != owner);
    }

    pub(crate) fn thread_server(&self, key: ThreadKey) -> Option<ThreadServerChangedNotification> {
        self.request_status.assignment(key)
    }

    // [ag] A replacement can serve one chat before the daemon changes its selected package.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn newest_server_release(
        &self,
        owner: BackendId,
        home: &std::path::Path,
    ) -> Option<String> {
        let installed = codex_app_server_daemon::fork_release::installed_daemon_versions(home).ok();
        let packages = installed
            .iter()
            .flat_map(|(current, next)| std::iter::once(current).chain(next));
        self.request_status
            .threads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|(key, _)| key.backend_id == owner)
            .map(|(_, server)| &server.version)
            .chain(packages)
            .filter_map(|server| {
                let version = codex_app_server_daemon::fork_release::fork_version(server)?;
                Some((version, server))
            })
            .max()
            .map(|(_, version)| version.clone())
    }

    pub(crate) fn any_daemon_updating(&self) -> bool {
        !self
            .request_status
            .servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    pub(crate) fn daemon_updating(&self, owner: BackendId) -> bool {
        self.request_status.updating(owner)
    }

    pub(crate) fn channel(&self) -> UnboundedSender<AppEvent> {
        self.channel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Preserve queued callbacks before allowing surviving widgets to send on the new mailbox.
    pub(crate) fn migrate_views(
        views: &[&Self],
        old: &mut UnboundedReceiver<AppEvent>,
        new: &UnboundedSender<AppEvent>,
    ) {
        // Each widget owns a distinct channel lock. Producers acquire only their own lock.
        let mut channels: Vec<_> = views
            .iter()
            .map(|sender| {
                sender
                    .channel
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
            })
            .collect();
        old.close();
        while let Ok(event) = old.try_recv() {
            let inner = match &event {
                AppEvent::BackendCompletion { event, .. } => event.as_ref(),
                event => event,
            };
            if let AppEvent::ThreadViewEvent { view_id, .. } = inner
                && views.iter().any(|sender| sender.view_id() == view_id)
            {
                let _ = new.send(event);
            }
        }
        for channel in &mut channels {
            **channel = new.clone();
        }
    }

    pub(crate) fn for_app(app_event_tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            view_routing: ViewRouting::App,
            ..Self::new(app_event_tx)
        }
    }

    pub(crate) fn for_widget(&self, backend_id: Option<crate::backend_id::BackendId>) -> Self {
        let mut sender = self.new_scope(self.channel());
        sender.view.backend_id = backend_id.or(self.backend_id);
        sender.backend_id = self.backend_id;
        sender.generation = self.generation;
        if sender.view_routing == ViewRouting::App {
            sender.view_routing = ViewRouting::View;
        }
        sender
    }

    pub(crate) fn view_id(&self) -> &ThreadViewId {
        &self.view
    }

    pub(crate) fn view_focused(&self) -> bool {
        self.view.parked_key().is_none()
    }

    pub(crate) fn routes_to_view(&self) -> bool {
        self.view_routing == ViewRouting::View || !self.view_focused()
    }

    #[cfg(test)]
    pub(crate) fn for_backend(&self, backend_id: crate::backend_id::BackendId) -> Self {
        Self {
            backend_id: Some(backend_id),
            ..self.new_scope(self.channel())
        }
    }

    /// Reset callback routing without invalidating drafts from the same TUI session.
    pub(crate) fn new_scope(&self, app_event_tx: UnboundedSender<AppEvent>) -> Self {
        Self {
            channel: Arc::new(Mutex::new(app_event_tx)),
            voice_only: Arc::default(),
            system_sleep: self.system_sleep.clone(),
            pasted_images: self.pasted_images.clone(),
            request_status: self.request_status.clone(),
            backend_id: None,
            generation: None,
            view_routing: self.view_routing,
            view: ThreadViewId::default(),
        }
    }

    pub(crate) fn for_connection(
        &self,
        backend_id: crate::backend_id::BackendId,
        generation: uuid::Uuid,
    ) -> Self {
        Self {
            backend_id: Some(backend_id),
            generation: Some(generation),
            ..self.new_scope(self.channel())
        }
    }

    /// Send an event to the app event channel. If it fails, we swallow the
    /// error and log it.
    pub(crate) fn send(&self, event: AppEvent) {
        // A parked voice owner keeps processing its session, but its UI and queued
        // typed work must not act on the visible session. Thread-scoped metadata still applies.
        if self.voice_only.load(Ordering::Relaxed)
            && !event.is_allowed_from_parked_voice()
            && !(self.view.parked_key().is_some()
                && matches!(
                    event,
                    AppEvent::InsertHistoryCell(_)
                        | AppEvent::StartCommitAnimation
                        | AppEvent::StopCommitAnimation
                        | AppEvent::CommitRealtimeTranscriptHistory
                        | AppEvent::CompleteBackgroundCommand(_)
                        | AppEvent::ConsolidateAgentMessage { .. }
                        | AppEvent::ConsolidateProposedPlan(_)
                        | AppEvent::DiscardCloudFragment { .. }
                        | AppEvent::CorrectFlushedAgentMessage { .. }
                ))
        {
            return;
        }
        // Record inbound events for high-fidelity session replay.
        // Avoid double-logging Ops; those are logged at the point of submission.
        if !matches!(event, AppEvent::CodexOp(_)) {
            session_log::log_inbound_app_event(&event);
        }
        if self.try_send_scoped(event).is_none() {
            tracing::error!("failed to send event: channel closed");
        }
    }

    pub(crate) fn scope_event(&self, event: AppEvent) -> AppEvent {
        let event = if self.routes_to_view() {
            AppEvent::ThreadViewEvent {
                view_id: self.view_id().clone(),
                event: Box::new(event),
            }
        } else {
            event
        };
        match (self.backend_id, self.generation) {
            (Some(backend_id), Some(generation)) => AppEvent::BackendCompletion {
                backend_id,
                generation,
                event: Box::new(event),
            },
            _ => event,
        }
    }

    pub(crate) fn try_send_scoped(&self, event: AppEvent) -> Option<()> {
        let event = self.scope_event(event);
        self.channel
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(event)
            .ok()
    }

    pub(crate) fn interrupt(&self) {
        self.send(AppEvent::CodexOp(AppCommand::interrupt()));
    }

    pub(crate) fn compact(&self, keep_percent: Option<u8>) {
        self.send(AppEvent::CodexOp(AppCommand::Compact { keep_percent }));
    }

    pub(crate) fn set_thread_name(&self, name: String) {
        self.send(AppEvent::CodexOp(AppCommand::set_thread_name(name)));
    }

    pub(crate) fn review(&self, target: ReviewTarget) {
        self.send(AppEvent::CodexOp(AppCommand::review(target)));
    }

    pub(crate) fn user_input_answer(
        &self,
        thread_id: ThreadId,
        id: AppServerRequestId,
        response: ToolRequestUserInputResponse,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::user_input_answer(id, response),
        });
    }

    pub(crate) fn exec_approval(
        &self,
        thread_id: ThreadId,
        id: String,
        decision: CommandExecutionApprovalDecision,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::exec_approval(id, /*turn_id*/ None, decision),
        });
    }

    pub(crate) fn request_permissions_response(
        &self,
        thread_id: ThreadId,
        id: AppServerRequestId,
        response: RequestPermissionsResponse,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::request_permissions_response(id, response),
        });
    }

    pub(crate) fn patch_approval(
        &self,
        thread_id: ThreadId,
        id: String,
        decision: FileChangeApprovalDecision,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::patch_approval(id, decision),
        });
    }

    pub(crate) fn resolve_elicitation(
        &self,
        thread_id: ThreadId,
        server_name: String,
        request_id: AppServerRequestId,
        decision: McpServerElicitationAction,
        content: Option<serde_json::Value>,
        meta: Option<serde_json::Value>,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::resolve_elicitation(server_name, request_id, decision, content, meta),
        });
    }

    pub(crate) fn resolve_user_verification(
        &self,
        thread_id: ThreadId,
        server_name: String,
        request_id: AppServerRequestId,
        response: UserVerificationResponse,
    ) {
        self.send(AppEvent::SubmitThreadOp {
            thread_id,
            op: AppCommand::resolve_user_verification(server_name, request_id, response),
        });
    }
}
