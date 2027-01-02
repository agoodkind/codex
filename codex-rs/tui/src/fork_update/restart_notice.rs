//! [ag] The daemon can resume work before this terminal restarts.

use crate::cli_restart::RestartNotice;
use crate::history_cell::ForkNotice;
use crate::history_cell::HistoryCell;
use crate::history_cell::InterruptionNotice;
use crate::tui::FrameRequester;
use codex_protocol::ThreadId;
use codex_status_format::NoticeStyle;
use ratatui::text::Line;
use std::collections::HashMap;
#[cfg(not(test))]
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;

#[derive(Default)]
struct State {
    notice: Option<RestartNotice>,
    pending: bool,
    deferred: Option<(InterruptionNotice, FrameRequester)>,
    activity: Option<(Instant, Line<'static>)>,
    showing_completion: bool,
    last_status: Option<Line<'static>>,
    last_turn: Option<String>,
    turns: HashMap<ThreadId, String>,
    restart: Option<Restart>,
}

struct Resumed {
    running: Option<String>,
    notice: InterruptionNotice,
    deadline: Option<Instant>,
}

struct Restart {
    resumed: Option<Resumed>,
    thread: ThreadId,
    turn: Option<String>,
    started_ms: Option<u64>,
    finished_ms: Option<u64>,
    receipt: Option<InterruptionNotice>,
}

pub(crate) fn begin_restart(thread: ThreadId, turn: Option<String>, started_ms: Option<u64>) {
    access(|state| {
        state.restart = Some(Restart {
            resumed: None,
            thread,
            turn,
            started_ms,
            finished_ms: None,
            receipt: None,
        })
    });
}

// Keep the server receipt until this terminal accepts input. Replays reuse the measured interval.
pub(crate) fn server_notice(
    thread: Option<ThreadId>,
    notice: InterruptionNotice,
) -> Option<InterruptionNotice> {
    access(|state| {
        let Some(restart) = state.restart.as_mut().filter(|restart| {
            codex_restart_policy::matches_receipt(
                restart.thread,
                thread,
                restart.turn.as_deref(),
                notice.0.as_deref(),
            )
        }) else {
            return Some(notice);
        };
        if let Some(end) = restart.finished_ms {
            return Some(notice.include_restart(restart.started_ms, end));
        }
        restart.receipt = Some(notice);
        None
    })
}

pub(crate) fn finish_restart(
    thread: Option<ThreadId>,
    now: impl FnOnce() -> u64,
) -> Option<InterruptionNotice> {
    access(|state| {
        let restart = state.restart.as_mut()?;
        if Some(restart.thread) != thread || restart.finished_ms.is_some() {
            return None;
        }
        let end = now();
        restart.finished_ms = Some(end);
        if restart.resumed.is_some() {
            state.last_turn = restart.turn.clone();
            return None;
        }
        let notice = restart
            .receipt
            .take()
            .unwrap_or_else(InterruptionNotice::updated);
        Some(notice.include_restart(restart.started_ms, end))
    })
}

const NOTICE_DURATION: Duration = Duration::from_secs(60);

pub(crate) fn remember_resumed_update(thread: ThreadId, active: &str, notice: InterruptionNotice) {
    access(|state| {
        let Some(restart) = &mut state.restart else {
            return;
        };
        if !codex_restart_policy::matches_receipt(
            restart.thread,
            Some(thread),
            restart.turn.as_deref(),
            notice.0.as_deref(),
        ) || restart.resumed.is_some()
        {
            return;
        }
        restart.resumed = Some(Resumed {
            running: Some(active.to_owned()),
            notice,
            deadline: None,
        });
        if restart.finished_ms.is_some() && state.showing_completion {
            state.activity = None;
            state.showing_completion = false;
        }
    });
}

pub(crate) fn combined_source(thread: ThreadId, source: &str) -> bool {
    access(|state| {
        state.restart.as_ref().is_some_and(|restart| {
            restart.thread == thread
                && restart.turn.as_deref() == Some(source)
                && restart.resumed.is_some()
        })
    })
}

pub(crate) fn resumed_update(thread: ThreadId, frames: &FrameRequester) -> Option<Line<'static>> {
    access(|state| {
        let restart = state.restart.as_ref().filter(|r| r.thread == thread)?;
        let resumed = restart.resumed.as_ref()?;
        if let Some(deadline) = resumed.deadline {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            if remaining.is_zero() {
                return None;
            }
            frames.schedule_frame_in(remaining);
        }
        resumed
            .notice
            .resumed_line(restart.started_ms, restart.finished_ms?)
    })
}

pub(crate) fn check_resumed_history(thread: ThreadId, turns: &[codex_app_server_protocol::Turn]) {
    access(|state| {
        if let Some(restart) = &mut state.restart
            && restart.thread == thread
            && let Some(resumed) = &mut restart.resumed
            && let Some(running) = &resumed.running
            && turns.iter().any(|turn| {
                turn.id == *running
                    && turn.status != codex_app_server_protocol::TurnStatus::InProgress
            })
        {
            resumed.running = None;
        }
    });
}

pub(crate) fn viewed_update(thread: ThreadId, frames: &FrameRequester) {
    access(|state| {
        let Some(restart) = state
            .restart
            .as_mut()
            .filter(|r| r.thread == thread && r.finished_ms.is_some())
        else {
            return;
        };
        let Some(resumed) = &mut restart.resumed else {
            return;
        };
        if resumed.deadline.is_none() && resumed.running.is_none() {
            resumed.deadline = Some(Instant::now() + NOTICE_DURATION);
            frames.schedule_frame_in(NOTICE_DURATION);
        }
    });
}

pub(crate) fn show_result(line: Line<'static>, frames: &FrameRequester) {
    access(|state| {
        state.showing_completion = false;
        state.activity = Some((Instant::now() + NOTICE_DURATION, line));
    });
    frames.schedule_frame();
}

pub(crate) fn show_completion(notice: InterruptionNotice, frames: &FrameRequester) {
    if let Some(line) = notice.display_lines(u16::MAX).pop() {
        access(|state| {
            state.last_turn = notice.0;
            state.showing_completion = true;
            state.activity = Some((Instant::now() + NOTICE_DURATION, line));
        });
        frames.schedule_frame();
    }
}

pub(crate) fn show_daemon_completion(notice: InterruptionNotice, frames: &FrameRequester) {
    if notice.0.as_deref().is_some_and(completion_pending) {
        // F6 can postpone the CLI restart after the daemon has already updated.
        access(|state| state.deferred = Some((notice, frames.clone())));
        return;
    }
    if let Some(id) = &notice.0
        && access(|state| state.last_turn.replace(id.clone()).as_ref() == Some(id))
    {
        return;
    }
    if let Some(line) = notice.daemon_line() {
        show_result(line, frames);
    }
}

pub(crate) fn snapshot_failed(frames: &FrameRequester) {
    use ratatui::style::Stylize;

    access(|state| {
        state.pending = false;
        if let Some((notice, _)) = state.deferred.take() {
            state.last_turn = notice.0;
        }
    });
    let version = codex_build_info::runtime_version();
    show_result(
        Line::from(format!(
            "Codex could not save input for restart. This terminal still runs {version}."
        ))
        .yellow(),
        frames,
    );
}

pub(crate) fn refresh_result(frames: &FrameRequester) {
    let banner = super::banner();
    let status = banner
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if matches!(status.notice, ForkNotice::Checking) {
        return;
    }
    update_result(&status.notice, frames);
}

pub(crate) fn update_result(notice: &ForkNotice, frames: &FrameRequester) {
    let result = notice
        .is_local_result()
        .then(|| Line::from(notice.styled(&crate::status::update_palette())));
    let changed = access(|state| {
        if state.last_status == result {
            return false;
        }
        if let Some((_, line)) = &state.activity
            && Some(line) == state.last_status.as_ref()
        {
            state.activity = None;
        }
        state.last_status = result.clone();
        true
    });
    if changed && let Some(line) = result {
        show_result(line, frames);
    }
}

pub(crate) fn completion(frames: &FrameRequester) -> Option<Line<'static>> {
    if access(|state| state.showing_completion) {
        return activity(frames);
    }
    None
}

pub(crate) fn activity(frames: &FrameRequester) -> Option<Line<'static>> {
    access(|state| {
        let (deadline, line) = state.activity.as_ref()?;
        let now = Instant::now();
        let Some(remaining) =
            codex_release_status::remaining_notice_time(deadline.into_std(), now.into_std())
        else {
            state.activity = None;
            return None;
        };
        // Earlier redraws can replace the pending frame, so request expiry on each draw.
        frames.schedule_frame_in(remaining);
        Some(line.clone())
    })
}

fn access<T>(f: impl FnOnce(&mut State) -> T) -> T {
    #[cfg(test)]
    {
        // Each test renders its own terminal.
        thread_local! {
            static STATE: std::cell::RefCell<State> = std::cell::RefCell::default();
        }
        STATE.with_borrow_mut(f)
    }
    #[cfg(not(test))]
    {
        static STATE: std::sync::LazyLock<Mutex<State>> = std::sync::LazyLock::new(Mutex::default);
        f(&mut STATE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }
}

pub(crate) fn set_restart_notice(notice: Option<RestartNotice>) -> bool {
    access(|state| {
        if state.notice == notice {
            return false;
        }
        state.notice = notice;
        true
    })
}

pub(crate) fn restart_notice() -> Option<RestartNotice> {
    access(|state| state.notice.clone())
}

pub(crate) fn defer_completion(pending: bool) {
    let deferred = access(|state| {
        state.pending = pending;
        if pending { None } else { state.deferred.take() }
    });
    if let Some((notice, frames)) = deferred {
        show_daemon_completion(notice, &frames);
    }
}

pub(crate) fn remember_reconnecting_turns(turns: &HashMap<ThreadId, String>) {
    access(|state| state.turns.clone_from(turns));
}

pub(crate) fn reconnecting_turn(thread: ThreadId) -> Option<String> {
    access(|state| state.turns.get(&thread).cloned())
}

pub(crate) fn completion_pending(turn: &str) -> bool {
    access(|state| state.pending && state.turns.values().any(|id| id == turn))
}
