//! [ag] A verified release restarts each local terminal after five quiet seconds.

use super::App;
use super::AppServerTarget;
use super::TuiEvent;
use crate::cli_restart::Restart;
use crate::cli_restart::Session;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;
use crossterm::event::KeyEventKind;
use crossterm::event::KeyModifiers;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;

const QUIET: Duration = Duration::from_secs(5);
const LATER: Duration = Duration::from_secs(15 * 60);

struct Countdown {
    path: PathBuf,
    deadline: Instant,
    postponed: bool,
    typing: bool,
    announced: bool,
}

impl Countdown {
    fn start(path: PathBuf, now: Instant) -> Self {
        Self {
            path,
            deadline: now + QUIET,
            postponed: false,
            typing: false,
            announced: false,
        }
    }

    fn input(&mut self, event: &TuiEvent, now: Instant) -> bool {
        if self.postponed {
            return false;
        }
        match event {
            TuiEvent::Key(KeyEvent {
                code: KeyCode::F(6),
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                ..
            }) => {
                self.deadline = now + LATER;
                self.typing = false;
                self.announced = false;
                self.postponed = true;
                return true;
            }
            TuiEvent::Key(KeyEvent {
                kind: KeyEventKind::Press | KeyEventKind::Repeat,
                ..
            })
            | TuiEvent::Paste(_) => {
                self.deadline = now + QUIET;
                self.typing = true;
                self.announced = false;
            }
            _ => {}
        }
        false
    }

    fn remaining(&mut self, now: Instant) -> u64 {
        if self.postponed && now >= self.deadline {
            self.postponed = false;
            self.deadline = now + QUIET;
        }
        self.deadline
            .saturating_duration_since(now)
            .as_millis()
            .div_ceil(1000) as u64
    }
}

pub(super) struct Updates {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    _monitor: Option<crate::fork_update::Monitor>,
    receiver: mpsc::UnboundedReceiver<PathBuf>,
    countdown: Option<Countdown>,
    #[cfg(unix)]
    last_save: Option<(codex_protocol::ThreadId, Instant)>,
    wake: Option<Instant>,
}

impl Updates {
    pub(super) fn new(app: &App) -> Self {
        let (tx, receiver) = mpsc::unbounded_channel::<PathBuf>();
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        let monitor = if app.config.check_for_update_on_startup {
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
                    move |path| {
                        if crate::cli_restart::failed_candidate() != Some(path.as_path()) {
                            let _ = tx.send(path);
                        }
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
        #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
        let _ = (tx, app);
        Self {
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            _monitor: monitor,
            receiver,
            countdown: None,
            #[cfg(unix)]
            last_save: None,
            wake: None,
        }
    }

    pub(super) async fn tick(&mut self) {
        let wake = self.wake;
        tokio::select! {
            Some(path) = self.receiver.recv() => {
                self.countdown = Some(Countdown::start(path, Instant::now()));
            }
            _ = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
    }

    pub(super) fn input(&mut self, event: &TuiEvent) -> bool {
        let Some(countdown) = self.countdown.as_mut() else {
            return false;
        };
        let handled = countdown.input(event, Instant::now());
        if handled || countdown.typing {
            self.wake = Some(Instant::now());
        }
        handled
    }

    pub(super) fn update(
        &mut self,
        app: &mut App,
        inline: bool,
        safe: bool,
        reporter: Option<&super::terminal_resume::Reporter>,
    ) -> Option<Restart> {
        let countdown = self.countdown.as_mut()?;
        let now = Instant::now();
        self.wake = Some(now + Duration::from_secs(1));
        if !matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
            || app.reconnect.offline
            || app.chat_widget.daemon_updating()
            || app
                .background_voice
                .as_ref()
                .is_some_and(|voice| voice.has_realtime_handoff())
            || app.daemon_restart.is_some()
            || app.chat_widget.is_read_only_view()
            || app.chat_widget.dot_room.is_some()
            || app.overlay.is_some()
            || app.defer_input_for_editor()
        {
            if !countdown.postponed {
                countdown.deadline = now + QUIET;
            }
            notice(app, None);
            return None;
        }
        // A new thread can have an ID before the daemon writes its history.
        // Keep the editor usable if an older server cannot save it yet.
        #[cfg(unix)]
        if !countdown.postponed
            && let Some(id) = needs_persistence(app)
        {
            if self
                .last_save
                .is_none_or(|(previous, at)| previous != id || now >= at + Duration::from_secs(30))
            {
                self.last_save = Some((id, now));
                let home = app.config.codex_home.to_path_buf();
                tokio::spawn(async move {
                    match codex_app_server_transport::prepare_client_restart(&home, id).await {
                        Ok(true) => {}
                        Ok(false) => {
                            tracing::info!(%id,"Waiting for the server to save this chat before restarting")
                        }
                        Err(error) => {
                            tracing::warn!(%id,%error,"Cannot prepare chat for CLI restart")
                        }
                    }
                });
            }
            countdown.deadline = now + QUIET;
            notice(
                app,
                Some("Update ready · Waiting for this chat to be saved".into()),
            );
            return None;
        }
        let remaining = countdown.remaining(now);
        if countdown.postponed {
            notice(
                app,
                Some(format!(
                    "Update postponed · Restarting in {} min",
                    remaining.div_ceil(60)
                )),
            );
        } else if std::mem::take(&mut countdown.typing) {
            notice(app, Some("Update ready · Waiting for a pause".into()));
        } else if remaining > 0 {
            self.wake = Some(countdown.deadline.min(now + Duration::from_secs(1)));
            notice(
                app,
                Some(format!(
                    "Update ready · Restarting in {remaining}s · F6 to postpone"
                )),
            );
        } else if safe {
            if !countdown.announced && app.chat_widget.can_capture_restart_input() {
                countdown.announced = true;
                notice(app, Some("Restarting Codex…".into()));
                self.wake = Some(now + crate::tui::TARGET_FRAME_INTERVAL);
                return None;
            }
            match snapshot(app, countdown.path.clone(), inline, reporter) {
                Ok(Some(restart)) => return Some(restart),
                Ok(None) => {
                    countdown.deadline = now + QUIET;
                    countdown.announced = false;
                    notice(app, Some("Update ready · Waiting for a pause".into()));
                }
                Err(error) => {
                    tracing::warn!("Cannot save input for CLI restart: {error:#}");
                    self.countdown = None;
                    self.wake = None;
                    notice(app, Some("Could not restart Codex · See /status".into()));
                }
            }
        }
        None
    }
}

fn notice(app: &mut App, text: Option<String>) {
    #[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
    if crate::fork_update::set_restart_notice(text.clone()) {
        app.app_event_tx
            .send(crate::app_event::AppEvent::ForkStatusChanged);
        if let Some(text) = text {
            app.chat_widget.show_restart_notice(text);
        }
    }
    #[cfg(not(any(target_os = "macos", all(test, target_os = "linux"))))]
    let _ = (app, text);
}

// [ag] Dropping the last subscriber can discard a blank chat even after switching away.
#[cfg(unix)]
fn needs_persistence(app: &App) -> Option<codex_protocol::ThreadId> {
    let active = app.current_displayed_thread_id()?;
    if !app
        .chat_widget
        .rollout_path()
        .as_deref()
        .is_some_and(super::rollout_path_is_resumable)
    {
        return Some(active);
    }
    for (&id, blank) in &app.threads.overview.blank_sessions {
        if id == active
            || blank
                .session
                .rollout_path
                .as_deref()
                .is_some_and(super::rollout_path_is_resumable)
        {
            continue;
        }
        let key = app.thread_view_key(id);
        if app
            .threads
            .input_states
            .get(&key)
            .is_some_and(|input| input.has_unsent_input())
            || app
                .thread_views
                .get(key)
                .is_some_and(|view| view.chat_widget.has_unsent_input())
            || app
                .threads
                .thread_event_channels
                .get(&id)
                .is_some_and(|channel| {
                    channel.store.try_lock().map_or(true, |store| {
                        store
                            .input_state
                            .as_ref()
                            .is_some_and(|input| input.has_unsent_input())
                    })
                })
        {
            return Some(id);
        }
    }
    None
}

fn snapshot(
    app: &mut App,
    path: PathBuf,
    inline: bool,
    reporter: Option<&super::terminal_resume::Reporter>,
) -> anyhow::Result<Option<Restart>> {
    let Some(thread) = app.current_displayed_thread_id() else {
        return Ok(None);
    };
    let Some(input) = app.chat_widget.capture_restart_input()? else {
        return Ok(None);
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
        if key.backend_id != owner {
            return Ok(None);
        }
        if key.thread_id == thread {
            continue;
        }
        let Some(saved) = app.chat_widget.snapshot_parked(state)? else {
            return Ok(None);
        };
        parked.insert(key.thread_id, saved);
    }
    for (key, view) in app.thread_views.iter_mut() {
        let Some(key) = key else {
            continue;
        };
        if key == owner.thread(thread) {
            continue;
        }
        if !view.chat_widget.can_capture_restart_input() {
            return Ok(None);
        }
        if let Some(state) = view.chat_widget.capture_thread_input_state()
            && (state.has_unsent_input() || state.has_unconfirmed_messages())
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
    let session = Session {
        resume_token: reporter.map(|reporter| reporter.restart_token()),
        thread,
        input,
        parked,
        home: app.config.codex_home.to_path_buf(),
        cwd: app.config.cwd.to_path_buf(),
        inline,
    };
    Ok(Some(Restart::new(path, session)?))
}

#[cfg(target_os = "macos")]
pub(super) async fn restore(app: &mut App) -> color_eyre::Result<()> {
    let Some(session) = crate::cli_restart::take_session() else {
        return Ok(());
    };
    color_eyre::eyre::ensure!(
        matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
            && app.config.codex_home.as_path() == session.home
            && app.current_displayed_thread_id() == Some(session.thread),
        "Cannot restore the original daemon conversation"
    );
    for (id, input) in session.parked {
        let state = app.chat_widget.restore_parked(input)?;
        let key = app.thread_view_key(id);
        app.threads.input_states.insert(key, state);
    }
    let mut active = session.input;
    app.reconcile_saved_session_input(session.thread, &mut active.state)
        .await;
    app.chat_widget.restore_restart_input(active)?;
    if crate::cli_restart::failed_candidate().is_some() {
        notice(
            app,
            Some("Could not restart Codex · Kept the previous version".into()),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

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
        let restart = snapshot(&mut app, "candidate".into(), false, None)?.unwrap();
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
        assert!(snapshot(&mut app, "candidate".into(), false, None)?.is_none());
        Ok(())
    }

    #[cfg(unix)]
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
        assert_eq!(countdown.remaining(start + QUIET), 4);
        assert!(!countdown.input(&key(KeyCode::Esc), typing));
        assert!(!countdown.input(&TuiEvent::Paste("draft".into()), typing));
        assert!(countdown.input(&key(KeyCode::F(6)), typing));
        assert!(!countdown.input(&key(KeyCode::Char('y')), typing + QUIET));
        assert_eq!(countdown.remaining(typing + QUIET), 895);
        assert_eq!(countdown.remaining(typing + LATER), 5);
        assert_eq!(countdown.remaining(typing + LATER + QUIET), 0);
    }
}
