//! [ag] Only a focused terminal waits for ten quiet seconds before a CLI update.

use super::App;
use super::AppServerTarget;
use super::TuiEvent;
use crate::cli_restart::Restart;
use crate::cli_restart::RestartKind;
use crate::cli_restart::RestartNotice;
use crate::cli_restart::Session;
use crate::cli_restart::SideDraft;
use codex_restart_policy::Input;
use codex_restart_policy::NextStep;
use codex_restart_policy::Notice;
use codex_restart_policy::POLL_INTERVAL;
#[cfg(any(unix, windows))]
use codex_restart_policy::ParkedInput;
use codex_restart_policy::Status;
use codex_restart_policy::TICKET_LIFETIME;
use codex_restart_policy::TerminalState;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use std::collections::HashMap;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio::time::Instant;

mod controls; // [ag] Handle the last opportunity to cancel an automatic restart.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod coordinated; // [ag] Follow the local daemon's update deadline.
#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
#[path = "cli_update/coordinated/unsupported.rs"]
mod coordinated; // [ag] These platforms do not have a managed updater.
mod snapshot; // [ag] Finalize the restart snapshot.

struct Countdown {
    path: PathBuf,
    version: String,
    timer: codex_restart_policy::Countdown,
}

impl Countdown {
    fn start(path: PathBuf, now: Instant) -> Self {
        Self {
            path,
            version: String::new(),
            timer: codex_restart_policy::Countdown::start(now.into_std()),
        }
    }

    fn input(&mut self, event: &TuiEvent, now: Instant) -> bool {
        let input = match event {
            TuiEvent::Key(KeyEvent {
                code: KeyCode::F(6),
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                ..
            }) => Input::Postpone,
            TuiEvent::Key(KeyEvent {
                kind: KeyEventKind::Press | KeyEventKind::Repeat,
                ..
            })
            | TuiEvent::Paste(_) => Input::Activity,
            TuiEvent::FocusLost => Input::FocusLost,
            TuiEvent::FocusGained => Input::FocusGained,
            _ => return false,
        };
        self.timer.input(input, now.into_std())
    }
}

#[cfg(test)]
mod manual_tests; // [ag]

enum Manual {
    Checking(tokio::task::JoinHandle<anyhow::Result<PathBuf>>),
    Checked(anyhow::Result<PathBuf>),
}

pub(super) struct Updates {
    cancel_until: Option<Instant>,
    manual: Option<Manual>,
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    _monitor: Option<crate::fork_update::Monitor>,
    receiver: mpsc::UnboundedReceiver<(String, Option<PathBuf>)>,
    countdown: Option<Countdown>,
    rejected: Option<String>,
    coordinated: coordinated::Update,
    #[cfg(any(unix, windows))]
    last_save: Option<(codex_protocol::ThreadId, Instant)>,
    temporary: HashMap<codex_protocol::ThreadId, (uuid::Uuid, Instant)>,
    reservation:
        Option<tokio::sync::oneshot::Receiver<(codex_protocol::ThreadId, Option<uuid::Uuid>)>>,
    wake: Option<Instant>,
}

impl Updates {
    pub(super) fn new(app: &App) -> Self {
        let (tx, receiver) = mpsc::unbounded_channel();
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        let monitor = if crate::uses_fork_updates() && app.config.check_for_update_on_startup {
            let sender = app.app_event_tx.clone();
            let redraw = move || sender.send(crate::app_event::AppEvent::ForkStatusChanged);
            let result = if matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
                && crate::cli_restart::enabled()
            {
                let servers = app.app_event_tx.clone();
                let owner = app.selected_backend_id();
                let home = app.config.codex_home.to_path_buf();
                crate::fork_update::monitor(
                    redraw,
                    move || servers.newest_server_release(owner, &home),
                    move |version, path| {
                        let path = path.filter(|path| {
                            crate::cli_restart::failed_candidate() != Some(path.as_path())
                        });
                        let _ = tx.send((version, path));
                    },
                )
                .map(Some)
            } else {
                crate::fork_update::startup(redraw).map(|()| None)
            };
            match result {
                Ok(guard) => guard,
                Err(error) => {
                    tracing::warn!("Cannot start fork update check: {error:#}");
                    None
                }
            }
        } else {
            None
        };
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let _ = (tx, app);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        let supports_restart = monitor
            .as_ref()
            .is_some_and(|monitor| monitor.supports_restart);
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let supports_restart = false;
        Self {
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            _monitor: monitor,
            receiver,
            cancel_until: None,
            countdown: None,
            rejected: None,
            coordinated: coordinated::Update::new(app, supports_restart),
            manual: None,
            #[cfg(any(unix, windows))]
            last_save: None,
            temporary: HashMap::new(),
            reservation: None,
            wake: None,
        }
    }

    pub(super) fn request(&mut self, app: &mut App) {
        if !matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. }) {
            app.chat_widget.add_error_message(
                "/restart requires a connection to the local Codex daemon.".into(),
            );
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if crate::cli_restart::enabled() {
            let home = app.config.codex_home.to_path_buf();
            let cwd = app.config.cwd.to_path_buf();
            self.prepare_manual(app, move || {
                crate::fork_update::manual_candidate(&home, &cwd)
            });
            return;
        }
        app.chat_widget
            .add_error_message("This CLI does not support /restart.".into());
    }

    fn prepare_manual(
        &mut self,
        app: &mut App,
        check: impl FnOnce() -> anyhow::Result<PathBuf> + Send + 'static,
    ) {
        if self.manual.is_none() {
            self.manual = Some(Manual::Checking(tokio::task::spawn_blocking(check)));
            notice(app, Some(RestartNotice::Preparing));
        }
    }

    fn cancel_manual(&mut self, app: &mut App, message: String) {
        self.manual = None;
        self.wake = self.countdown.as_ref().map(|_| Instant::now());
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        crate::fork_update::defer_completion(false);
        self.coordinated.cancel_cli_when_finished(app);
        notice(app, None);
        app.chat_widget.add_error_message(message);
    }

    pub(super) async fn tick(&mut self) {
        if let Some(deadline) = self.cancel_until {
            tokio::time::sleep_until(deadline).await;
            return;
        }
        if let Some(Manual::Checking(check)) = &mut self.manual {
            let result = check
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result);
            self.manual = Some(Manual::Checked(result));
            return;
        }
        let wake = self.wake;
        tokio::select! {
            result = async {
                match &mut self.reservation {
                    Some(receiver) => receiver.await,
                    None => std::future::pending().await,
                }
            } => {
                self.reservation = None;
                if let Ok((id, ticket)) = result {
                    let until = Instant::now() + TICKET_LIFETIME;
                    if let Some(ticket) = ticket {
                        self.temporary.insert(id, (ticket, until));
                    }
                }
            }
            Some((version, path)) = self.receiver.recv() => {
                if let Some(path) = path {
                    self.rejected = None;
                    let active = self.countdown.get_or_insert_with(|| {
                        Countdown::start(path.clone(), Instant::now())
                    });
                    active.path = path;
                    active.version = version;
                } else {
                    if self.countdown.as_ref().is_some_and(|active| active.version == version) {
                        self.countdown = None;
                    }
                    self.rejected = Some(version);
                }
            }
            () = self.coordinated.tick() => {}
            _ = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
    }

    pub(super) fn input(&mut self, event: &TuiEvent) -> bool {
        if self.manual.is_some() {
            return false;
        }
        let Some(countdown) = self.countdown.as_mut() else {
            return false;
        };
        let handled = countdown.input(event, Instant::now());
        if handled
            || matches!(
                event,
                TuiEvent::Key(_) | TuiEvent::Paste(_) | TuiEvent::FocusLost | TuiEvent::FocusGained
            )
        {
            self.wake = Some(Instant::now());
        }
        handled
    }

    pub(super) fn update(
        &mut self,
        app: &mut App,
        inline: bool,
        safe: bool,
        focused: bool,
        reporter: Option<&super::terminal_resume::Reporter>,
    ) -> Option<Restart> {
        let now = Instant::now();
        if app.reconnect.offline {
            self.temporary.clear();
            self.reservation = None;
            #[cfg(any(unix, windows))]
            {
                self.last_save = None;
            }
        }
        let shared = self
            .coordinated
            .poll(app, now, self.rejected.as_deref(), &mut self.countdown);
        if shared == coordinated::Restart::Wait && self.manual.is_none() {
            self.wake = None;
            return None;
        }
        let (path, kind, progress) = match &self.manual {
            Some(Manual::Checking(_)) => return None,
            Some(Manual::Checked(Err(error))) => {
                self.cancel_manual(app, format!("Cannot restart Codex: {error:#}"));
                return None;
            }
            Some(Manual::Checked(Ok(path))) => {
                if !matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. }) {
                    self.cancel_manual(
                        app,
                        "The connection changed. Run /restart in a local chat.".into(),
                    );
                    return None;
                }
                (
                    path,
                    RestartKind::Manual,
                    codex_restart_policy::Progress {
                        remaining: 0,
                        status: Status::Ready,
                    },
                )
            }
            None => {
                let countdown = self.countdown.as_mut()?;
                (
                    &countdown.path,
                    RestartKind::Update,
                    if shared == coordinated::Restart::Ready {
                        codex_restart_policy::Progress {
                            remaining: 0,
                            status: Status::Ready,
                        }
                    } else {
                        countdown.timer.poll(now.into_std(), focused)
                    },
                )
            }
        };
        let waiting_notice = match kind {
            RestartKind::Manual => RestartNotice::Preparing,
            RestartKind::Update => RestartNotice::Waiting,
        };
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        crate::fork_update::defer_completion(progress.status != Status::Postponed);
        self.wake = Some(now + POLL_INTERVAL);
        let terminal = TerminalState {
            local_daemon: matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. }),
            offline: app.reconnect.offline,
            read_only: app.chat_widget.is_read_only_view(),
            in_dot_room: app.chat_widget.dot_room.is_some(),
            overlay_blocks_restart: app.overlay.as_ref().is_some_and(|overlay| {
                overlay
                    .input_transcript()
                    .is_none_or(|reader| reader.is_dot_exchange() || reader.is_select_mode())
            }),
            selecting_transcript: app.transcript_view.is_select_mode(),
            editing_externally: app.chat_widget.external_editor_state()
                != crate::chatwidget::ExternalEditorState::Closed,
        };
        if !terminal.allows_restart() {
            if shared == coordinated::Restart::Independent {
                notice(app, None);
            }
            return None;
        }
        let waiting_for_daemon = app.reconnect.offline || self.reservation.is_some();
        if shared == coordinated::Restart::Independent {
            match progress.notice(focused, waiting_for_daemon || kind == RestartKind::Manual) {
                Notice::Hidden => notice(app, None),
                Notice::Countdown { remaining, wake_at } => {
                    self.wake = Some(Instant::from_std(wake_at));
                    notice(app, Some(RestartNotice::Countdown(remaining)));
                }
                Notice::Waiting => notice(app, Some(waiting_notice.clone())),
                Notice::Keep => {}
            }
        }
        if waiting_for_daemon {
            return None;
        }
        self.temporary.retain(|_, (_, until)| {
            codex_restart_policy::ticket_valid(now.into_std(), until.into_std())
        });
        // A new thread can have an ID before the daemon writes its history.
        // Keep the editor usable if an older server cannot save it yet.
        #[cfg(any(unix, windows))]
        let waiting = temporary_threads(app)
            .find(|id| !self.temporary.contains_key(id))
            .or_else(|| needs_persistence(app));
        #[cfg(any(unix, windows))]
        let next = progress.next_step(waiting);
        #[cfg(not(any(unix, windows)))]
        let next = progress.next_step(None::<codex_protocol::ThreadId>);
        #[cfg(any(unix, windows))]
        if let NextStep::Prepare(id) = &next {
            let id = *id;
            let last_save = self.last_save.map(|(id, at)| (id, at.into_std()));
            if codex_restart_policy::can_request_save(id, last_save, now.into_std()) {
                self.last_save = Some((id, now));
                let home = app.config.codex_home.to_path_buf();
                let temporary = temporary_threads(app)
                    .any(|thread| thread == id)
                    .then(uuid::Uuid::new_v4);
                let (sender, receiver) = tokio::sync::oneshot::channel();
                self.reservation = Some(receiver);
                tokio::spawn(async move {
                    match codex_app_server_transport::prepare_client_restart(&home, id, temporary)
                        .await
                    {
                        Ok(true) => {
                            let _ = sender.send((id, temporary));
                        }
                        Ok(false) => {
                            tracing::info!(%id,"Waiting for the server to save this chat before restarting")
                        }
                        Err(error) => {
                            tracing::warn!(%id,%error,"Cannot prepare chat for CLI restart")
                        }
                    }
                });
            }
            if shared == coordinated::Restart::Independent
                && progress.status == Status::Ready
                && focused
            {
                notice(app, Some(waiting_notice));
            }
            return None;
        }
        if next == NextStep::Snapshot {
            // Pending terminal or application events can still invalidate a snapshot.
            self.wake = Some(now + crate::tui::TARGET_FRAME_INTERVAL);
            if !safe {
                return None;
            }
            match snapshot(
                app,
                path.clone(),
                kind,
                inline,
                focused,
                reporter,
                &self.temporary,
            ) {
                Ok(Some(restart)) => return Some(restart),
                Ok(None) => {
                    self.wake = Some(now + POLL_INTERVAL);
                    if shared == coordinated::Restart::Independent {
                        notice(app, focused.then_some(waiting_notice));
                    }
                }
                Err(error) => {
                    tracing::warn!("Cannot save input for CLI restart: {error:#}");
                    if kind == RestartKind::Manual {
                        self.cancel_manual(
                            app,
                            format!("Cannot save input for CLI restart: {error:#}"),
                        );
                        return None;
                    }
                    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
                    crate::fork_update::snapshot_failed(&app.chat_widget.frame_requester());
                    self.countdown = None;
                    self.wake = None;
                    self.coordinated.cancel_cli(app);
                    notice(app, None);
                }
            }
        }
        None
    }
}

fn notice(app: &mut App, text: Option<RestartNotice>) {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    if crate::fork_update::set_restart_notice(text) {
        app.app_event_tx
            .send(crate::app_event::AppEvent::ForkStatusChanged);
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let _ = (app, text);
}

fn temporary_threads(app: &App) -> impl Iterator<Item = codex_protocol::ThreadId> + '_ {
    app.threads
        .side_threads
        .iter()
        .filter_map(|(&id, side)| {
            (side.storage == crate::app_server_session::SideChatStorage::Temporary).then_some(id)
        })
        .chain(
            app.current_displayed_thread_id()
                .filter(|_| app.chat_widget.config_ref().ephemeral),
        )
}

// [ag] Dropping the last subscriber can discard a blank chat even after switching away.
#[cfg(any(unix, windows))]
fn needs_persistence(app: &App) -> Option<codex_protocol::ThreadId> {
    let active = app.current_displayed_thread_id()?;
    let parked = app
        .threads
        .overview
        .blank_sessions
        .iter()
        .map(|(&id, blank)| (id, blank.session.rollout_path.as_deref()));
    codex_restart_policy::persistence_target(
        active,
        temporary_threads(app).any(|id| id == active),
        app.chat_widget.rollout_path().as_deref(),
        parked,
        |path| path.is_some_and(super::rollout_path_is_resumable),
        |id| parked_input(app, id),
    )
}

#[cfg(any(unix, windows))]
fn parked_input(app: &App, id: codex_protocol::ThreadId) -> ParkedInput {
    let key = app.thread_view_key(id);
    if app
        .threads
        .input_states
        .get(&key)
        .is_some_and(crate::chatwidget::ThreadInputState::has_restart_input)
        || app
            .thread_views
            .get(key)
            .is_some_and(|view| view.chat_widget.has_unsent_input())
    {
        return ParkedInput::Pending;
    }
    if let Some(channel) = app.threads.thread_event_channels.get(&id) {
        let Ok(store) = channel.store.try_lock() else {
            return ParkedInput::Busy;
        };
        if store
            .input_state
            .as_ref()
            .is_some_and(crate::chatwidget::ThreadInputState::has_restart_input)
        {
            return ParkedInput::Pending;
        }
    }
    ParkedInput::Empty
}

fn snapshot(
    app: &mut App,
    path: PathBuf,
    kind: RestartKind,
    inline: bool,
    focused: bool,
    reporter: Option<&super::terminal_resume::Reporter>,
    tickets: &HashMap<codex_protocol::ThreadId, (uuid::Uuid, Instant)>,
) -> anyhow::Result<Option<Restart>> {
    let Some(thread) = app.current_displayed_thread_id() else {
        return Ok(None);
    };
    // Keep the current editor open until the replacement can reconnect to the daemon.
    #[cfg(target_os = "macos")]
    if codex_app_server_daemon::fork_release::daemon_handoff_pending(
        app.config.codex_home.as_path(),
    )? {
        return Ok(None);
    }
    let Some(recovery_turns) = app.restart_turns() else {
        return Ok(None);
    };
    let mut temporary = HashMap::new();
    for id in temporary_threads(app) {
        let Some((ticket, _)) = tickets.get(&id) else {
            return Ok(None);
        };
        let Some(channel) = app.threads.thread_event_channels.get(&id) else {
            return Ok(None);
        };
        let Ok(store) = channel.store.try_lock() else {
            return Ok(None);
        };
        let snapshot = store.snapshot();
        let events = snapshot
            .events
            .into_iter()
            .filter_map(|event| match event {
                super::thread_events::ThreadBufferedEvent::Notification(n) => Some(*n),
                _ => None,
            })
            .collect();
        temporary.insert(
            id,
            crate::cli_restart::Temporary {
                ticket: *ticket,
                turns: snapshot.turns,
                events,
            },
        );
    }
    let mut side_drafts = Vec::new();
    for (parent, pane) in &app.threads.sidebars {
        let Some(creation) = &pane.creation else {
            continue;
        };
        let Some(parent) = *parent else {
            return Ok(None);
        };
        if creation.owner != app.selected_backend_id() {
            return Ok(None);
        }
        let (failure, cleanup) = match &creation.state {
            super::sidebar::CreationState::Failed { message, cleanup } => (message.clone(), *cleanup),
            super::sidebar::CreationState::Waiting { .. } => (
                "Codex restarted before the server confirmed the side chat. Check for an existing chat before retrying.".into(),
                None,
            ),
        };
        side_drafts.push(SideDraft::Creating {
            parent,
            message: creation.message.clone(),
            failure,
            cleanup,
        });
    }
    let mut sides = Vec::new();
    for (&id, state) in &app.threads.side_threads {
        if let Some(message) = &state.opening_message {
            side_drafts.push(SideDraft::Opening {
                id,
                message: message.clone(),
            });
        }
        let parent = state.parent_thread_id;
        let visible = app
            .threads
            .sidebars
            .get(&Some(parent))
            .and_then(super::sidebar::SidebarPane::visible_content)
            == Some(super::sidebar::SidebarContent::Chat(id));
        sides.push(crate::cli_restart::Side {
            id,
            parent,
            visible,
        });
    }
    sides.sort_by_key(|side| {
        app.threads
            .sidebars
            .get(&Some(side.parent))
            .and_then(|pane| {
                pane.chat_tabs()
                    .ids
                    .iter()
                    .position(|tab| *tab == crate::sidebar_tab_strip::SidebarTab::Chat(side.id))
            })
    });
    let Some(input) = app.chat_widget.capture_restart_input(side_drafts)? else {
        return Ok(None);
    };
    let mut voice = crate::cli_restart::VoiceReplay {
        captions: app.threads.pending_realtime_transcript_replay.clone(),
        speech: app.threads.pending_realtime_speech_replay.clone(),
        order: app.threads.realtime_replay_order.clone(),
    };
    let mut parked = HashMap::new();
    let owner = app.thread_views.selected_backend_id();
    // [ag] Preserve drafts from inactive channels as well as chats in the overview.
    for (&id, channel) in &app.threads.thread_event_channels {
        if id == thread {
            continue;
        }
        let Ok(store) = channel.store.try_lock() else {
            return Ok(None);
        };
        let state = store.input_state.clone();
        drop(store);
        if let Some(state) = state {
            if channel.backend_id.is_some_and(|backend| backend != owner) {
                return Ok(None);
            }
            let Some(saved) = app.chat_widget.snapshot_parked(&state)? else {
                return Ok(None);
            };
            parked.insert(id, saved);
        }
    }
    for (key, state) in &app.threads.input_states {
        match codex_restart_policy::draft_snapshot(key.backend_id, owner, key.thread_id, thread) {
            codex_restart_policy::DraftSnapshot::ForeignBackend => return Ok(None),
            codex_restart_policy::DraftSnapshot::Active => continue,
            codex_restart_policy::DraftSnapshot::Parked => {}
        }
        let Some(saved) = app.chat_widget.snapshot_parked(state)? else {
            return Ok(None);
        };
        parked.insert(key.thread_id, saved);
    }
    for (key, view) in app
        .thread_views
        .iter_including_voice_mut(&mut app.background_voice)
    {
        let Some(key) = key else {
            continue;
        };
        let captions = view.chat_widget.realtime_transcript_cells_for_replay();
        for (id, turn, item) in view.chat_widget.undelivered_realtime_speech_for_replay() {
            if key.backend_id != owner {
                return Ok(None);
            }
            voice.speech.entry(id).or_default().push((turn, item));
            if !voice.order.contains(&id) {
                voice.order.push_back(id);
            }
        }
        if !captions.is_empty() {
            if key.backend_id != owner {
                return Ok(None);
            }
            voice.captions.insert(key.thread_id, captions);
            if !voice.order.contains(&key.thread_id) {
                voice.order.push_back(key.thread_id);
            }
        }
        if key == owner.thread(thread) {
            continue;
        }
        if !view.chat_widget.can_capture_restart_input() {
            return Ok(None);
        }
        if let Some(state) = view.chat_widget.capture_thread_input_state()
            && state.has_restart_input()
        {
            if key.backend_id != owner {
                return Ok(None);
            }
            let Some(saved) = view.chat_widget.snapshot_parked(&state)? else {
                return Ok(None);
            };
            parked.insert(key.thread_id, saved);
        }
    }
    snapshot::finalize_voice(&mut voice);
    let chooser = if let Some(focus) = app.chooser_focus() {
        let Some(sidebar) = app.sidebar() else {
            return Ok(None);
        };
        let chat = match sidebar.input_state().choice {
            super::sidebar::ChooserSelection::New => None,
            super::sidebar::ChooserSelection::Chat(id)
                if app.threads.side_threads.contains_key(&id) =>
            {
                Some(id)
            }
            _ => return Ok(None),
        };
        Some((focus == super::sidebar::PaneFocus::Sidebar, chat))
    } else {
        None
    };
    let transcript = match &app.overlay {
        Some(crate::pager_overlay::Overlay::Transcript(reader)) => reader.restart_transcript(),
        _ => app
            .transcript_view
            .restart_transcript(&app.transcript_cells),
    };
    let session = Session {
        previous_version: Some(codex_build_info::runtime_version().to_owned()),
        // Only the final snapshot that passes the input and focus checks starts a restart.
        restart_started_ms: Some(chrono::Utc::now().timestamp_millis() as u64),
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        interrupted_turn: app
            .chat_widget
            .resumed_source()
            .or_else(|| crate::fork_update::reconnecting_turn(thread)),
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        interrupted_turn: None,
        keep_screen: !inline,
        recovery_turns,
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        task_tool_token: crate::cli_restart::task_tool_token(),
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        task_tool_callers: crate::dynamic_tools_mcp::saved_callers(),
        chooser,
        voice_ended: app.voice_owner_thread_id().is_some(),
        transcript,
        unfocused: !focused,
        voice,
        temporary,
        sides,
        resume_token: reporter.map(super::terminal_resume::Reporter::restart_token),
        thread,
        input,
        parked,
        home: app.config.codex_home.to_path_buf(),
        cwd: app.config.cwd.to_path_buf(),
        inline,
    };
    Ok(Some(Restart::new(path, session, kind)?))
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(super) async fn restore(
    app: &mut App,
    tui: &mut crate::tui::Tui,
    server: &mut crate::app_server_session::AppServerSession,
) -> color_eyre::Result<()> {
    let Some(session) = crate::cli_restart::take_session() else {
        return Ok(());
    };
    restore_session(app, tui, server, session).await
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
async fn restore_session(
    app: &mut App,
    tui: &mut crate::tui::Tui,
    server: &mut crate::app_server_session::AppServerSession,
    mut session: Session,
) -> color_eyre::Result<()> {
    let root = session.root();
    color_eyre::eyre::ensure!(
        matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
            && codex_restart_policy::owns_session(
                session.home.as_path(),
                app.config.codex_home.as_path(),
                root,
                app.current_displayed_thread_id(),
            ),
        "Cannot restore the original daemon conversation"
    );
    if let Some(memory) = session.temporary.remove(&root) {
        let channel = app.ensure_thread_channel(root);
        {
            let mut store = channel.store.lock().await;
            restore_temporary(&mut store, memory);
        }
        if let Some(snapshot) = app.snapshot_for_replay(root).await {
            app.render_thread_snapshot(tui, server, root, snapshot, false)
                .await?;
        }
    }
    let visible = session
        .sides
        .iter()
        .find(|side| side.parent == root && side.visible)
        .map(|side| side.id);
    for side in session.sides {
        let mut started = server
            .resume_thread(
                &app.local_settings,
                app.config.clone(),
                side.id,
                crate::app_server_session::ResumeModelSettings::PreserveSideConversation,
            )
            .await?;
        app.claim_started_thread(server, side.id).await?;
        let mut state = super::side::SideThreadState::new(side.parent);
        started.session.forked_from_id = None;
        {
            let channel = app.ensure_thread_channel(side.id);
            channel.backend_id = Some(server.backend_id());
            let mut store = channel.store.lock().await;
            store.set_session(started.session, started.turns);
            if let Some(memory) = session.temporary.remove(&side.id) {
                restore_temporary(&mut store, memory);
            } else {
                state.storage = crate::app_server_session::SideChatStorage::Attached;
            }
        }
        app.threads.side_threads.insert(side.id, state);
        app.upsert_agent_picker_thread(side.id, None, None, false);
        app.sync_agent_picker_thread(side.id);
        let pane = app.threads.sidebars.entry(Some(side.parent)).or_default();
        pane.chat_ready(side.id);
        if side.visible {
            pane.show(
                super::sidebar::SidebarContent::Chat(side.id),
                super::sidebar::PaneFocus::Main,
            );
        }
    }
    Box::pin(app.recover_background_chats(server)).await;
    for (id, input) in session.parked {
        let mut state = app.chat_widget.restore_parked(input)?;
        app.reconcile_saved_session_input(id, &mut state).await;
        if id == root {
            app.chat_widget.restore_thread_input_state(
                Some(state),
                crate::chatwidget::ThreadInputStateRestoreMode {
                    preserve_in_flight_turn: true,
                },
            );
        } else if let Some(channel) = app.threads.thread_event_channels.get(&id) {
            channel.store.lock().await.input_state = Some(state);
        } else {
            let key = app.thread_view_key(id);
            app.threads.input_states.insert(key, state);
        }
    }
    if session.thread != root {
        app.select_agent_thread(tui, server, session.thread).await?;
        color_eyre::eyre::ensure!(
            app.current_displayed_thread_id() == Some(session.thread),
            "Cannot restore the active side chat"
        );
    }
    if let Some(child) = visible {
        restore_split(app, tui, root, child).await?;
    }
    app.sync_side_thread_ui();
    let mut active = session.input;
    app.reconcile_saved_session_input(session.thread, &mut active.state)
        .await;
    for draft in app.chat_widget.restore_restart_input(active)? {
        match draft {
            SideDraft::Opening { id, message } => {
                let side = app.threads.side_threads.get_mut(&id).ok_or_else(|| {
                    color_eyre::eyre::eyre!(
                        "Cannot restore the opening message for missing side chat {id}"
                    )
                })?;
                side.opening_message = Some(message);
            }
            SideDraft::Creating {
                parent,
                message,
                failure,
                cleanup,
            } => {
                let pane = app.threads.sidebars.entry(Some(parent)).or_default();
                pane.creation = Some(super::sidebar::SideCreation {
                    saved: None,
                    owner: server.backend_id(),
                    state: super::sidebar::CreationState::Failed {
                        message: failure,
                        cleanup,
                    },
                    message,
                });
            }
        }
    }
    if session.voice_ended {
        app.chat_widget.add_info_message(
            "The CLI update ended the voice call. Start voice again to continue.".into(),
            None,
        );
    }
    if let Some((focused, chat)) = session.chooser {
        let pane = app.threads.sidebars.entry(Some(root)).or_default();
        let focus = if focused {
            super::sidebar::PaneFocus::Sidebar
        } else {
            super::sidebar::PaneFocus::Main
        };
        pane.show(super::sidebar::SidebarContent::Chooser, focus);
        pane.restore_choice(chat.map_or(
            super::sidebar::ChooserSelection::New,
            super::sidebar::ChooserSelection::Chat,
        ));
    }
    if session.transcript.unreadable.is_some() {
        app.chat_widget.add_info_message(
            "Codex could not restore the transcript view after restarting.".into(),
            None,
        );
        return Ok(());
    }
    if session.inline && session.transcript.detailed {
        app.open_transcript_overlay(tui);
    }
    if let Some(crate::pager_overlay::Overlay::Transcript(reader)) = &mut app.overlay {
        reader.restore_restart_transcript(session.transcript);
    } else {
        let view = app.thread_views.current_mut();
        view.transcript_view
            .restore_restart_transcript(&view.transcript_cells, session.transcript);
    }
    Ok(())
}

// The split renderer needs both editors, even before the first focus change.
async fn restore_split(
    app: &mut App,
    tui: &mut crate::tui::Tui,
    parent: codex_protocol::ThreadId,
    child: codex_protocol::ThreadId,
) -> color_eyre::Result<()> {
    use super::sidebar::PaneFocus;
    use super::sidebar::SidebarContent;
    let (peer, focus) = if app.current_displayed_thread_id() == Some(child) {
        (parent, PaneFocus::Sidebar)
    } else {
        (child, PaneFocus::Main)
    };
    app.threads
        .sidebars
        .entry(Some(parent))
        .or_default()
        .show(SidebarContent::Chat(child), focus);
    if !app.side_retention_enabled(tui) || app.view_for_thread(peer).is_some() {
        return Ok(());
    }
    let snapshot = app.snapshot_for_replay(peer).await.ok_or_else(|| {
        color_eyre::eyre::eyre!("Cannot restore the other chat in the split view")
    })?;
    let session = snapshot
        .session
        .ok_or_else(|| color_eyre::eyre::eyre!("Missing split chat session"))?;
    let key = app.thread_view_key(peer);
    let init = app.chatwidget_init_for_forked_or_resumed_thread(tui, app.config.clone(), None);
    let mut widget = crate::chatwidget::ChatWidget::new_with_app_event(init);
    widget.park_view(key);
    widget.set_queue_autosend_suppressed(true);
    if peer == child {
        widget.handle_side_thread_session(session);
    } else {
        widget.handle_thread_session_quiet(session);
    }
    widget.replay_backend_thread_turns(
        snapshot.turns,
        crate::chatwidget::ReplayKind::ThreadSnapshot,
        &app.app_server_target,
    );
    widget.restore_thread_input_state(
        snapshot.input_state,
        crate::chatwidget::ThreadInputStateRestoreMode {
            preserve_in_flight_turn: true,
        },
    );
    // Selecting the passive chat must replay any events received during startup.
    app.thread_views
        .insert(key, super::thread_views::ThreadView::new(widget));
    Ok(())
}

// Temporary history belongs to the terminal. The server replies with its live turn.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
fn restore_temporary(
    store: &mut super::thread_events::ThreadEventStore,
    mut memory: crate::cli_restart::Temporary,
) {
    let live = std::mem::take(&mut store.turns);
    for turn in live {
        memory.turns.retain(|previous| previous.id != turn.id);
        memory.turns.push(turn);
    }
    store.set_turns(memory.turns);
    for mut notification in memory.events {
        if !store.repeats_cloud_history(&mut notification) {
            store.push_notification(notification);
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod failure_tests;

#[cfg(all(test, target_os = "macos"))]
mod handoff_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use codex_restart_policy::POSTPONEMENT;
    use codex_restart_policy::QUIET;
    use pretty_assertions::assert_eq;
    use std::time::Duration;

    #[tokio::test(start_paused = true)]
    async fn ag_background_restart_preserves_focus_and_input_twice() -> anyhow::Result<()> {
        use crate::app::tests::make_test_app_with_channels;
        use crate::app::tests::test_thread_session;
        use crate::app::tests::test_turn;
        use crate::chatwidget::ExternalEditorState;
        use codex_app_server_protocol::ServerNotification;
        use codex_app_server_protocol::TurnStartedNotification;
        use codex_app_server_protocol::TurnStatus;
        let temp = tempfile::tempdir()?;
        let file = temp.path().join("saved");
        std::fs::write(&file, b"saved")?;
        let thread = codex_protocol::ThreadId::new();
        let mut session = test_thread_session(thread, temp.path().to_owned());
        session.rollout_path = Some(file);
        let original_input = "unsent draft";
        for initial_focus in [true, false] {
            let mut focused = initial_focus;
            let (mut app, _events, _ops) = make_test_app_with_channels().await;
            app.configure_test_session_quiet(session.clone());
            app.chat_widget.apply_external_edit(original_input.into());
            for candidate in ["second", "third"] {
                app.config.check_for_update_on_startup = false;
                app.app_server_target = AppServerTarget::LocalDaemon {
                    endpoint: crate::resolve_remote_addr("ws://127.0.0.1:9999").unwrap(),
                    allow_embedded_fallback: false,
                };
                app.chat_widget.handle_server_notification(
                    ServerNotification::TurnStarted(TurnStartedNotification {
                        thread_id: thread.to_string(),
                        turn: test_turn("busy", TurnStatus::InProgress, vec![]),
                    }),
                    None,
                );
                assert!(app.chat_widget.is_task_running_for_test());
                app.set_daemon_updating(app.selected_backend_id(), true);
                let mut updates = Updates::new(&app);
                let (sender, receiver) = mpsc::unbounded_channel();
                updates.receiver = receiver;
                sender.send((String::new(), Some(candidate.into())))?;
                updates.tick().await;
                let start = Instant::now();
                if focused {
                    for seconds in (1..=10).rev() {
                        app.reconnect.offline = seconds <= 7;
                        assert!(
                            updates
                                .update(&mut app, false, true, focused, None)
                                .is_none()
                        );
                        #[cfg(any(
                            target_os = "macos",
                            target_os = "linux",
                            target_os = "windows"
                        ))]
                        assert_eq!(
                            crate::fork_update::restart_notice(),
                            Some(RestartNotice::Countdown(seconds))
                        );
                        tokio::time::advance(Duration::from_secs(1)).await;
                    }
                    assert!(
                        updates
                            .update(&mut app, false, true, focused, None)
                            .is_none()
                    );
                    app.reconnect.offline = false;
                } else {
                    app.chat_widget
                        .set_external_editor_state(ExternalEditorState::Active);
                    assert!(
                        updates
                            .update(&mut app, false, true, focused, None)
                            .is_none()
                    );
                    app.chat_widget
                        .set_external_editor_state(ExternalEditorState::Closed);
                }
                let restart = updates
                    .update(&mut app, false, true, focused, None)
                    .unwrap();
                assert_eq!(
                    Instant::now() - start,
                    if focused { QUIET } else { Duration::ZERO }
                );
                let envelope = serde_json::to_value(restart)?;
                let mut payload: serde_json::Value =
                    serde_json::from_str(envelope["input"].as_str().unwrap())?;
                let unreadable = if initial_focus {
                    serde_json::json!({"version": 1, "position": "invalid"})
                } else {
                    serde_json::json!({
                        "version": u32::MAX,
                        "detailed": true,
                        "position": null,
                        "search": null,
                    })
                };
                if candidate == "third" {
                    payload["transcript"] = unreadable.clone();
                } else {
                    payload["transcript"]
                        .as_object_mut()
                        .unwrap()
                        .remove("version");
                    payload["input"]["state"]
                        .as_object_mut()
                        .unwrap()
                        .remove("version");
                }
                let mut future_input = payload.clone();
                future_input["input"]["state"]["version"] = serde_json::json!(u32::MAX);
                let error = serde_json::from_value::<Session>(future_input)
                    .err()
                    .unwrap();
                assert_eq!(
                    error.to_string(),
                    "Codex cannot read this saved input version"
                );
                let saved: Session = serde_json::from_value(payload)?;
                if candidate == "third" {
                    assert_eq!(saved.transcript.unreadable.as_ref(), Some(&unreadable));
                    assert_eq!(serde_json::to_value(&saved.transcript)?, unreadable);
                } else {
                    assert!(saved.transcript.unreadable.is_none());
                }
                focused = !saved.unfocused;
                assert_eq!(focused, initial_focus);
                let (mut resumed, _events, _ops) = make_test_app_with_channels().await;
                resumed.configure_test_session_quiet(session.clone());
                resumed.chat_widget.restore_restart_input(saved.input)?;
                let restored_input = resumed.chat_widget.composer_draft_snapshot().text;
                assert_eq!(restored_input, original_input);
                app = resumed;
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn ag_cli_restart_keeps_drafts_with_their_daemon() -> anyhow::Result<()> {
        use crate::app::tests::make_test_app_with_channels;
        use crate::backend_id::BackendId;
        use codex_protocol::ThreadId;

        let (mut app, _events, _ops) = make_test_app_with_channels().await;
        let active = ThreadId::new();
        let parked = ThreadId::new();
        let owner = app.selected_backend_id();
        app.configure_test_thread_quiet(active);
        app.chat_widget.apply_external_edit("parked draft".into());
        let saved = app.chat_widget.capture_thread_input_state().unwrap();
        app.threads
            .input_states
            .insert(owner.thread(parked), saved.clone());
        app.chat_widget.apply_external_edit("active draft".into());
        let restart = snapshot(
            &mut app,
            "candidate".into(),
            RestartKind::Update,
            false,
            true,
            None,
            &HashMap::new(),
        )?
        .unwrap();
        let envelope = serde_json::to_value(restart)?;
        let session: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
        assert_eq!(session.thread, active);
        assert_eq!(session.parked.len(), 1);
        let (mut resumed, _events, _ops) = make_test_app_with_channels().await;
        resumed.chat_widget.restore_restart_input(session.input)?;
        assert_eq!(
            resumed.chat_widget.composer_draft_snapshot().text,
            "active draft"
        );
        let (_, input) = session.parked.into_iter().next().unwrap();
        assert_eq!(resumed.chat_widget.restore_parked(input)?, saved);
        // A second backend can use the same thread ID.
        app.threads
            .input_states
            .insert(BackendId::new().thread(parked), saved);
        assert!(
            snapshot(
                &mut app,
                "candidate".into(),
                RestartKind::Update,
                false,
                true,
                None,
                &HashMap::new()
            )?
            .is_none()
        );
        Ok(())
    }

    #[tokio::test]
    async fn ag_restart_preserves_completed_captions_after_voice_closes() -> anyhow::Result<()> {
        let (mut app, _events, _ops) = crate::app::tests::make_test_app_with_channels().await;
        let active = codex_protocol::ThreadId::new();
        app.configure_test_thread_quiet(active);
        crate::chatwidget::activate_voice_for_thread(&mut app.chat_widget, active);
        let attempt = |app: &mut App| {
            snapshot(
                app,
                "candidate".into(),
                RestartKind::Update,
                false,
                true,
                None,
                &HashMap::new(),
            )
        };
        let restart = attempt(&mut app)?.expect("voice must not delay restart");
        let envelope = serde_json::to_value(restart)?;
        let session: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
        assert!(session.voice_ended);
        app.chat_widget.reset_realtime_conversation();
        app.chat_widget
            .restore_realtime_transcript_cells(std::collections::VecDeque::from([
                crate::chatwidget::RealtimeTranscriptRecord {
                    role: "user".into(),
                    text: "retained caption".into(),
                    complete: true,
                    before_turn_id: None,
                },
            ]));
        let restart = attempt(&mut app)?.unwrap();
        let envelope = serde_json::to_value(restart)?;
        let session: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
        assert!(!session.voice_ended);
        assert_eq!(session.voice.captions[&active].len(), 1);
        assert_eq!(session.voice.captions[&active][0].text, "retained caption");
        Ok(())
    }

    #[tokio::test]
    async fn ag_restart_reopens_temporary_side_chat_through_its_parent() -> anyhow::Result<()> {
        let (mut app, _events, _ops) = crate::app::tests::make_test_app_with_channels().await;
        let parent = codex_protocol::ThreadId::new();
        let side = codex_protocol::ThreadId::new();
        app.configure_test_thread_quiet(side);
        app.ensure_thread_channel(side);
        let mut child = super::super::side::SideThreadState::new(parent);
        child.opening_message = Some("first side prompt".into());
        app.threads.side_threads.insert(side, child);
        app.chat_widget.apply_external_edit("side draft".into());
        let attempt = |app: &mut App, tickets: &HashMap<_, _>| {
            snapshot(
                app,
                "candidate".into(),
                RestartKind::Update,
                false,
                true,
                None,
                tickets,
            )
        };
        assert!(attempt(&mut app, &HashMap::new())?.is_none());
        let ticket = uuid::Uuid::new_v4();
        let tickets = HashMap::from([(side, (ticket, Instant::now() + QUIET))]);
        let restart = attempt(&mut app, &tickets)?.unwrap();
        let envelope = serde_json::to_value(restart)?;
        assert_eq!(envelope["thread"], serde_json::to_value(parent)?);
        let session: Session = serde_json::from_str(envelope["input"].as_str().unwrap())?;
        assert_eq!(session.thread, side);
        assert_eq!(session.temporary[&side].ticket, ticket);
        let (mut resumed, _events, _ops) = crate::app::tests::make_test_app_with_channels().await;
        let drafts = resumed.chat_widget.restore_restart_input(session.input)?;
        assert!(
            matches!(&drafts[..], [SideDraft::Opening { id, message }] if *id == side && message.text == "first side prompt")
        );
        assert_eq!(
            resumed.chat_widget.composer_draft_snapshot().text,
            "side draft"
        );
        Ok(())
    }

    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn ag_restart_prepares_a_parked_blank_chat_before_disconnecting() -> anyhow::Result<()> {
        use crate::app::tests::make_test_app_with_channels;
        use crate::app::tests::test_thread_session;
        use crate::app_server_session::AppServerStartedThread;
        use codex_protocol::ThreadId;
        let (mut app, _events, _ops) = make_test_app_with_channels().await;
        let active = ThreadId::new();
        let parked = ThreadId::new();
        let temp = tempfile::tempdir()?;
        let mut session = test_thread_session(active, temp.path().to_owned());
        let saved = temp.path().join("saved");
        std::fs::write(&saved, b"saved")?;
        session.rollout_path = Some(saved);
        app.configure_test_session_quiet(session);
        let mut blank = test_thread_session(parked, temp.path().to_owned());
        let path = temp.path().join("blank");
        blank.rollout_path = Some(path.clone());
        app.threads.overview.blank_sessions.insert(
            parked,
            AppServerStartedThread {
                session: blank,
                turns: vec![],
                blocks_direct_input: false,
                task_tools_available: false,
            },
        );
        app.chat_widget
            .apply_external_edit("draft in another chat".into());
        let input = app.chat_widget.capture_thread_input_state().unwrap();
        let key = app.thread_view_key(parked);
        app.threads.input_states.insert(key, input);
        assert_eq!(needs_persistence(&app), Some(parked));
        std::fs::write(&path, [])?;
        assert_eq!(needs_persistence(&app), Some(parked));
        std::fs::write(path, b"saved")?;
        assert_eq!(needs_persistence(&app), None);
        Ok(())
    }

    #[test]
    fn ag_restart_waits_for_quiet_and_f6_postpones_without_consuming_escape() {
        let start = Instant::now();
        let mut countdown = Countdown::start("candidate".into(), start);
        let key = |code| TuiEvent::Key(KeyEvent::new(code, KeyModifiers::NONE));
        let typing = start + Duration::from_secs(4);
        assert!(!countdown.input(&key(KeyCode::Char('x')), typing));
        assert_eq!(
            countdown
                .timer
                .poll((start + QUIET).into_std(), true)
                .remaining,
            4
        );
        assert!(!countdown.input(&key(KeyCode::Esc), typing));
        assert!(!countdown.input(&TuiEvent::Paste("draft".into()), typing));
        assert!(countdown.input(&key(KeyCode::F(6)), typing));
        assert!(!countdown.input(&key(KeyCode::Char('y')), typing + QUIET));
        let mut remaining = |now: Instant| countdown.timer.poll(now.into_std(), true).remaining;
        assert_eq!(remaining(typing + QUIET), 890);
        assert_eq!(remaining(typing + POSTPONEMENT), 10);
        assert_eq!(remaining(typing + POSTPONEMENT + QUIET), 0);
    }
}
