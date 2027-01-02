//! [ag] Fork behavior in the main event loop: CLI restarts, server updates, and suggestions.

use super::*;
use crate::app::backend_sessions::BackendSessions;
use crate::app::cli_update::Updates;
use crate::app_server_session::ResumeModelSettings;
use crate::backend_id::BackendId;
use crate::resume_permissions::ResumePermissions;
pub(super) use codex_restart_policy::Readiness;
use std::io;

#[cfg(not(debug_assertions))]
pub(super) fn upgrade_version(
    settings: &crate::local_settings::LocalSettings,
    environment: &EnvironmentManager,
) -> Option<String> {
    if crate::uses_fork_updates() {
        return None;
    }
    crate::updates::get_upgrade_version(
        settings,
        environment.http_client_factory().network_policy(),
    )
}

/// Request views show the update status of the server that owns each request.
pub(super) fn share_request_status(
    events: &AppEventSender,
    server: &mut AppServerSession,
    others: &mut [AppServerSession],
) {
    for server in std::iter::once(server).chain(others) {
        server.fork.request_status = events.request_status.clone();
    }
}

/// After a CLI restart, rejoin the current turn with its existing model and permissions.
pub(super) fn rejoin(
    permissions: ResumePermissions,
    model: ResumeModelSettings,
) -> (ResumePermissions, ResumeModelSettings) {
    if crate::cli_restart::resuming() {
        (ResumePermissions::default(), ResumeModelSettings::Reconnect)
    } else {
        (permissions, model)
    }
}

/// Restore drafts only after replaying the daemon's current conversation.
pub(super) async fn restore(
    app: &mut App,
    tui: &mut tui::Tui,
    server: &mut AppServerSession,
) -> Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    crate::app::cli_update::restore(app, tui, server).await?;
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let _ = (app, tui, server);
    Ok(())
}

/// Checks for a new CLI and records the restart that ends the event loop.
pub(super) struct RestartLoop {
    updates: Updates,
    awaiting_input: bool,
    restart: Option<crate::cli_restart::Restart>,
}

impl RestartLoop {
    /// Confirm startup before any queued follow-up runs.
    pub(super) fn start(app: &mut App) -> Result<Self> {
        let updates = Updates::new(app);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if crate::cli_restart::resuming() {
            crate::cli_restart::acknowledge()
                .map_err(|error| color_eyre::eyre::eyre!("{error}"))?;
            app.chat_widget.maybe_send_next_queued_input();
        }
        Ok(Self {
            updates,
            awaiting_input: crate::cli_restart::resuming(),
            restart: None,
        })
    }

    pub(super) fn resume_input(&mut self, app: &mut App, readiness: &Readiness) {
        if !self.awaiting_input || !readiness.accepts_input(app.reconnect.offline) {
            return;
        }
        self.awaiting_input = false;
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if crate::fork_update::restart_notice() == Some(crate::cli_restart::RestartNotice::Updating)
        {
            crate::fork_update::set_restart_notice(None);
            app.chat_widget.request_redraw();
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(notice) =
            crate::fork_update::finish_restart(app.current_displayed_thread_id(), || {
                chrono::Utc::now().timestamp_millis() as u64
            })
        {
            crate::fork_update::show_completion(notice, &app.chat_widget.frame_requester());
        } else if crate::cli_restart::failed_candidate().is_some() {
            use ratatui::style::Stylize;
            crate::fork_update::show_result(
                ratatui::text::Line::from(
                    "Codex could not restart after the update. Run codex update to retry.",
                )
                .red(),
                &app.chat_widget.frame_requester(),
            );
        }
    }

    pub(super) fn request(&mut self, app: &mut App) {
        self.updates.request(app);
    }

    pub(super) async fn tick(&mut self) {
        self.updates.tick().await;
    }

    /// F6 postpones only a pending update. Other keys retain their actions.
    pub(super) fn input(&mut self, app: &mut App, event: &TuiEvent) -> bool {
        self.updates.control_input(app, event)
    }

    /// An active daemon turn alone never delays a terminal update.
    pub(super) fn on_tick(
        &mut self,
        app: &mut App,
        tui: &mut tui::Tui,
        readiness: &Readiness,
        input_is_idle: impl FnOnce() -> bool,
    ) -> Option<Result<ExitReason>> {
        let safe = readiness.can_snapshot(
            app.pending_startup_thread_start,
            app.pending_input_drain.is_some(),
        );
        let focused = tui.is_terminal_focused();
        let elapsed = self.updates.finish_window(app);
        let restart = self.updates.update(
            app,
            !tui.is_owned_screen(),
            safe,
            focused,
            tui.terminal_resume.as_deref(),
        )?;
        if !input_is_idle() || focused != tui.is_terminal_focused() {
            return None;
        }
        if !elapsed && restart.kind == crate::cli_restart::RestartKind::Update && focused {
            self.updates.open_window(app);
            return None;
        }
        let kind = restart.kind;
        self.restart = Some(restart);
        Some(
            self.show_restart(app, tui, kind)
                .map(|()| ExitReason::UserRequested),
        )
    }

    fn show_restart(
        &self,
        app: &mut App,
        tui: &mut tui::Tui,
        kind: crate::cli_restart::RestartKind,
    ) -> Result<()> {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        {
            use crate::cli_restart::RestartKind;
            use crate::cli_restart::RestartNotice;
            crate::fork_update::set_restart_notice(Some(match kind {
                RestartKind::Manual => RestartNotice::Restarting,
                RestartKind::Update => RestartNotice::Updating,
            }));
            let size = tui.prepare_draw_size()?;
            app.render_chat_widget_frame(tui, size)?;
        }
        Ok(())
    }

    pub(super) fn clear_screen(&self, tui: &mut tui::Tui) -> io::Result<()> {
        if self
            .restart
            .as_ref()
            .is_some_and(|restart| restart.keep_screen)
        {
            return Ok(());
        }
        tui.terminal.clear()
    }

    pub(super) fn pending(&self) -> bool {
        self.restart.is_some()
    }

    pub(super) fn take(&mut self) -> Option<crate::cli_restart::Restart> {
        self.restart.take()
    }

    /// The replacement restores the transcript and starts with audio off.
    pub(super) async fn stop_voice(&self, app: &mut App, backends: &mut BackendSessions) {
        if self.pending() && app.voice_owner_thread_id().is_some() {
            let slot = backends.registered_slot(app.selected_backend_id());
            app.stop_realtime_conversation(backends.session_at_mut(slot))
                .await;
        }
    }

    pub(super) fn archive_deadline(&self, wait: Duration) -> tokio::time::Instant {
        if self.pending() {
            tokio::time::Instant::now()
        } else {
            tokio::time::Instant::now() + wait
        }
    }

    pub(super) async fn shutdown(&self, backends: BackendSessions) -> io::Result<()> {
        if !self.pending() {
            return backends.shutdown().await;
        }
        tokio::time::timeout(Duration::from_secs(1), backends.shutdown())
            .await
            .unwrap_or_else(|_| {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The app server did not disconnect before CLI restart",
                ))
            })
    }

    /// The replacement CLI does not wait for a background server restart.
    pub(super) fn daemon_task(
        &self,
        app: &mut App,
    ) -> Option<JoinHandle<anyhow::Result<codex_app_server_daemon::LifecycleOutput>>> {
        if self.pending() {
            return None;
        }
        app.daemon_restart.take()
    }
}

impl App {
    pub(super) fn startup_input_readiness(
        &self,
        app_events_empty: bool,
    ) -> codex_restart_policy::StartupInputReadiness {
        codex_restart_policy::StartupInputReadiness {
            app_events_pending: !app_events_empty,
            protected_request_queued: self.has_queued_startup_protected_request(),
            protected_request_pending: self.startup_pending_protected_request,
            active_view: self.chat_widget.has_active_view(),
            widget_protected_request_pending: self.chat_widget.has_pending_protected_request(),
        }
    }

    /// Prepare restored state before replay removes duplicate saved replies.
    pub(super) fn prepare_startup_replay(&mut self, thread_id: ThreadId) {
        // Resume and fork can finish replay while the composer still accepts mode keys.
        self.chat_widget.defer_prompt_for_startup_mode();
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if matches!(self.app_server_target, AppServerTarget::LocalDaemon { .. })
            && let Some(voice) =
                crate::cli_restart::take_voice(thread_id, self.config.codex_home.as_path())
        {
            self.threads.pending_realtime_transcript_replay = voice.captions;
            self.threads.pending_realtime_speech_replay = voice.speech;
            self.threads.realtime_replay_order = voice.order;
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = thread_id;
    }

    /// Accept image drops only while two chats are visible.
    #[cfg(unix)]
    pub(super) fn sync_image_drops(
        &mut self,
        set_enabled: impl FnOnce(bool) -> io::Result<()>,
    ) -> Result<()> {
        if !crate::terminal_probe::image_drops_supported() {
            return Ok(());
        }
        let enabled = self.conversation_frame.side_pane().is_some() && self.overlay.is_none();
        if !enabled {
            self.cancel_image_drop()?;
        }
        set_enabled(enabled)?;
        Ok(())
    }

    pub(super) fn background_event_backend(&self, event: &AppEvent) -> Option<BackendId> {
        match event {
            AppEvent::DynamicToolThreadStarted {
                backend_id: Some(backend_id),
                ..
            }
            | AppEvent::DynamicToolResumeFailed {
                backend_id: Some(backend_id),
                ..
            }
            | AppEvent::ResolveCloudTaskRead {
                caller: crate::backend_id::ThreadKey { backend_id, .. },
                ..
            }
            | AppEvent::TaskToolsAvailable { backend_id, .. }
            | AppEvent::OlderThreadHistoryLoaded {
                key: crate::backend_id::ThreadKey { backend_id, .. },
                ..
            }
            | AppEvent::UserVerificationFinished { backend_id, .. }
            | AppEvent::ThreadTitleStarted { backend_id, .. }
            | AppEvent::GeneratedThreadTitle { backend_id, .. }
            | AppEvent::RecapStarted { backend_id, .. }
            | AppEvent::RecapGenerated { backend_id, .. }
            | AppEvent::SavedSideChatsLoaded { backend_id, .. }
            | AppEvent::SidebarDocumentResolved { backend_id, .. }
            | AppEvent::SidebarDocumentLoaded { backend_id, .. }
            | AppEvent::SidebarFilesLoaded { backend_id, .. }
            | AppEvent::SideChatArchived { backend_id, .. }
            | AppEvent::StartupThreadStarted { backend_id, .. } => Some(*backend_id),
            _ => self.voice_backend_for_event(event),
        }
    }

    pub(super) fn reconcile_startup_input(
        &mut self,
        app_events_empty: bool,
        draft: &mut Option<crate::bottom_pane::ComposerDraftSnapshot>,
        submit: &mut bool,
    ) {
        if self.reconnect.offline && !self.pending_startup_thread_start {
            *submit = false;
            self.chat_widget.cancel_startup_submission();
        }
        if self
            .startup_input_readiness(app_events_empty)
            .can_restore_draft()
        {
            self.chat_widget
                .restore_startup_input_when_ready(draft, submit);
        }
    }

    /// Return the server that started a title or suggestion request.
    pub(super) fn fork_event_backend(&self, event: &AppEvent) -> Option<BackendId> {
        match event {
            AppEvent::TitleTurnCompleted { thread_id, .. } => {
                Some(self.thread_view_key(*thread_id).backend_id)
            }
            AppEvent::PromptSuggestionStarted { backend_id, .. }
            | AppEvent::PromptSuggestionFinished { backend_id, .. } => Some(*backend_id),
            _ => None,
        }
    }

    /// Use the original server and cache when its chat finishes in the background.
    pub(super) async fn run_parked_suggestion(
        &mut self,
        tui: &tui::Tui,
        backends: &BackendSessions,
        displayed: BackendId,
        event: &AppEvent,
    ) -> bool {
        let AppEvent::GeneratePromptSuggestion(request) = event else {
            return false;
        };
        let owner = self.thread_view_key(request.thread_id).backend_id;
        if owner == displayed {
            return false;
        }
        let (Some(slot), Some(settings)) = (backends.slot(owner), backends.settings.get(&owner))
        else {
            request.cancellation.cancel();
            return true;
        };
        self.generate_prompt_suggestion(
            backends.session_at(slot),
            request.clone(),
            tui.frame_requester(),
            Some(settings),
        )
        .await;
        true
    }
}
