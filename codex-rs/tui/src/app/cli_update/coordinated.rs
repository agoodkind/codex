//! [ag] Keep the composer locked between daemon recovery and the CLI restart.

use super::*;
use codex_app_server_daemon::update_countdown::COUNTDOWN_DURATION;
use codex_app_server_daemon::update_countdown::UpdateCountdown;
use codex_app_server_daemon::update_countdown::UpdatePhase;
use std::time::Duration;

#[cfg(test)]
mod tests;

const POLL: Duration = Duration::from_millis(250);
const CLI_READY_LIMIT: Duration = Duration::from_secs(120);
type StatusRead = (u64, anyhow::Result<Option<UpdateCountdown>>);

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Restart {
    Independent,
    Wait,
    Ready,
}

pub(super) struct Update {
    next_poll: Option<Instant>,
    deadline: Option<Instant>,
    supports_restart: bool,
    home: Option<PathBuf>,
    reader: Option<tokio::task::JoinHandle<StatusRead>>,
    result: Option<StatusRead>,
    current: Option<UpdateCountdown>,
    sampled_at_ms: u64,
    cli_ready_by: Option<Instant>,
    ignored: Option<uuid::Uuid>,
    postponing: Option<tokio::task::JoinHandle<()>>,
    read_failed_at: Option<Instant>,
}

impl Update {
    pub(super) fn new(app: &App, supports_restart: bool) -> Self {
        Self {
            next_poll: crate::uses_fork_updates().then(Instant::now),
            deadline: None,
            supports_restart,
            home: local_home(app),
            reader: None,
            result: None,
            current: None,
            sampled_at_ms: 0,
            cli_ready_by: None,
            ignored: None,
            postponing: None,
            read_failed_at: None,
        }
    }

    pub(super) async fn tick(&mut self) {
        let deadline = self.deadline;
        tokio::select! {
            biased;
            () = async {
                if let Some(deadline) = deadline {
                    tokio::time::sleep_until(deadline).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                self.deadline = None;
                self.next_poll = Some(Instant::now());
                self.reader = None;
            }
            () = self.read() => {}
        }
    }

    async fn read(&mut self) {
        let Some(deadline) = self.next_poll else {
            return std::future::pending().await;
        };
        if self.reader.is_none() {
            tokio::time::sleep_until(deadline).await;
            let Some(home) = self.home.clone() else {
                self.next_poll = Some(Instant::now() + POLL_INTERVAL);
                return;
            };
            self.reader = Some(tokio::task::spawn_blocking(move || {
                (
                    epoch_ms(),
                    codex_app_server_daemon::update_countdown::status(&home),
                )
            }));
        }
        if let Some(reader) = &mut self.reader {
            self.result = Some(reader.await.unwrap_or_else(|error| (0, Err(error.into()))));
            self.reader = None;
        }
        let interval = if self.current.as_ref().is_some_and(|status| {
            matches!(status.phase, UpdatePhase::Countdown { deadline_ms }
                if deadline_ms.saturating_sub(epoch_ms()) <= COUNTDOWN_DURATION.as_millis() as u64)
        }) {
            POLL
        } else {
            POLL_INTERVAL
        };
        self.next_poll = Some(Instant::now() + interval);
    }

    pub(super) fn poll(
        &mut self,
        app: &mut App,
        now: Instant,
        rejected: Option<&str>,
        candidate: &mut Option<Countdown>,
    ) -> Restart {
        let home = local_home(app);
        if home != self.home {
            self.home = home;
            self.reader = None;
            self.result = None;
            self.clear(app);
        }
        if let Some((sampled_at_ms, result)) = self.result.take() {
            match result {
                Ok(status) => {
                    self.read_failed_at = None;
                    self.observe(app, status, sampled_at_ms);
                }
                Err(error) => {
                    if let Some(failed_at) = self.read_failed_at {
                        if now >= failed_at + CLI_READY_LIMIT {
                            self.clear(app);
                        }
                    } else {
                        self.read_failed_at = Some(now);
                        tracing::warn!(%error, "Cannot read the background server update status");
                    }
                }
            }
        }
        self.progress(app, now, epoch_ms(), rejected, candidate)
    }

    fn observe(&mut self, app: &mut App, status: Option<UpdateCountdown>, sampled_at_ms: u64) {
        let Some(status) = status else {
            self.clear(app);
            return;
        };
        let already_observed = self
            .current
            .as_ref()
            .is_some_and(|current| current.id == status.id);
        if self.ignored == Some(status.id)
            || (matches!(status.phase, UpdatePhase::Finished { .. }) && !already_observed)
        {
            self.clear(app);
            return;
        }
        if !already_observed {
            self.cli_ready_by = None;
        }
        self.current = Some(status);
        self.sampled_at_ms = sampled_at_ms;
    }

    fn progress(
        &mut self,
        app: &mut App,
        now: Instant,
        now_ms: u64,
        rejected: Option<&str>,
        candidate: &mut Option<Countdown>,
    ) -> Restart {
        let Some(status) = &self.current else {
            return Restart::Independent;
        };
        let needs_restart = status.restart_cli
            && self.supports_restart
            && rejected != Some(status.version.as_str())
            && status.version != codex_build_info::runtime_version();
        match status.phase {
            UpdatePhase::Countdown { deadline_ms } => {
                let remaining_ms = deadline_ms.saturating_sub(now_ms);
                self.deadline =
                    (remaining_ms > 0).then(|| now + Duration::from_millis(remaining_ms));
                let expired = self.sampled_at_ms >= deadline_ms;
                set_lock(app, expired);
                let remaining = remaining_ms.div_ceil(1000).max(1);
                notice(
                    app,
                    (!expired && remaining <= COUNTDOWN_DURATION.as_secs()).then_some(
                        if needs_restart {
                            RestartNotice::Countdown(remaining)
                        } else {
                            RestartNotice::DaemonCountdown(remaining)
                        },
                    ),
                );
                Restart::Wait
            }
            UpdatePhase::Updating => {
                self.deadline = None;
                set_lock(app, true);
                notice(app, None);
                Restart::Wait
            }
            UpdatePhase::Finished { installed } => {
                self.deadline = None;
                let matches_release = candidate
                    .as_ref()
                    .is_some_and(|candidate| candidate.version == status.version);
                if installed && app.reconnect.offline {
                    set_lock(app, true);
                    notice(app, None);
                    self.cli_ready_by = None;
                    return Restart::Wait;
                }
                if !installed || !needs_restart {
                    if status.restart_cli && matches_release {
                        *candidate = None;
                    }
                    self.clear(app);
                    return Restart::Independent;
                }
                set_lock(app, true);
                notice(app, None);
                if now >= *self.cli_ready_by.get_or_insert(now + CLI_READY_LIMIT) {
                    if matches_release {
                        *candidate = None;
                    }
                    self.cancel_cli(app);
                    app.chat_widget.add_error_message(
                        "Codex could not restart this terminal after the update. Run /restart to retry."
                            .into(),
                    );
                    return Restart::Independent;
                }
                if matches_release {
                    Restart::Ready
                } else {
                    Restart::Wait
                }
            }
        }
    }

    pub(super) fn cancel_cli(&mut self, app: &mut App) {
        self.ignored = self.current.as_ref().map(|current| current.id);
        self.clear(app);
    }

    pub(super) fn cancel_cli_when_finished(&mut self, app: &mut App) {
        if self
            .current
            .as_ref()
            .is_some_and(|current| matches!(current.phase, UpdatePhase::Finished { .. }))
        {
            self.cancel_cli(app);
        }
    }

    fn clear(&mut self, app: &mut App) {
        if self.current.take().is_some() {
            self.cli_ready_by = None;
            self.deadline = None;
            notice(app, None);
            set_lock(app, false);
        }
    }

    pub(super) fn input(&mut self, app: &mut App, event: &TuiEvent) -> Option<bool> {
        if self.home != local_home(app) {
            return None;
        }
        let status = self.current.as_ref()?;
        let UpdatePhase::Countdown { deadline_ms } = status.phase else {
            return Some(false);
        };
        let remaining = deadline_ms.saturating_sub(epoch_ms());
        if remaining == 0 || remaining > COUNTDOWN_DURATION.as_millis() as u64 {
            return Some(false);
        }
        if !matches!(
            event,
            TuiEvent::Key(KeyEvent {
                code: KeyCode::F(6),
                modifiers: KeyModifiers::NONE,
                kind: KeyEventKind::Press,
                ..
            })
        ) {
            return Some(false);
        }
        if self
            .postponing
            .as_ref()
            .is_none_or(|task| task.is_finished())
        {
            let home = app.config.codex_home.to_path_buf();
            let id = status.id;
            self.postponing = Some(tokio::task::spawn_blocking(move || {
                if let Err(error) = codex_app_server_daemon::update_countdown::postpone(&home, id) {
                    tracing::warn!(%error, "Cannot postpone the background server update");
                }
            }));
        }
        Some(true)
    }
}

fn local_home(app: &App) -> Option<PathBuf> {
    matches!(app.app_server_target, AppServerTarget::LocalDaemon { .. })
        .then(|| app.config.codex_home.to_path_buf())
}

fn epoch_ms() -> u64 {
    u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0)
}

fn set_lock(app: &mut App, locked: bool) {
    let owner = locked.then(|| app.selected_backend_id());
    if app.app_event_tx.set_coordinated_update(owner) {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        crate::fork_update::defer_completion(locked);
        if !locked && !app.reconnect.offline {
            app.chat_widget.maybe_send_next_queued_input();
        }
        app.chat_widget.request_redraw();
    }
}
