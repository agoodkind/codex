//! [ag] The daemon can resume work before this terminal restarts.

use crate::cli_restart::RestartNotice;
use crate::history_cell::ForkNotice;
use crate::history_cell::HistoryCell;
use crate::history_cell::InterruptionNotice;
use crate::tui::FrameRequester;
use codex_protocol::ThreadId;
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
    last_status: Option<Line<'static>>,
    last_turn: Option<String>,
    turns: HashMap<ThreadId, String>,
    restart: Option<Restart>,
}

struct Restart {
    thread: ThreadId,
    turn: Option<String>,
    started_ms: Option<u64>,
    finished_ms: Option<u64>,
    receipt: Option<InterruptionNotice>,
}

pub(crate) fn begin_restart(thread: ThreadId, turn: Option<String>, started_ms: Option<u64>) {
    access(|state| {
        state.restart = Some(Restart {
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
            Some(restart.thread) == thread && restart.turn.is_some() && restart.turn == notice.0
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
        let notice = restart
            .receipt
            .take()
            .unwrap_or_else(InterruptionNotice::updated);
        Some(notice.include_restart(restart.started_ms, end))
    })
}

const NOTICE_DURATION: Duration = Duration::from_secs(60);

pub(crate) fn show_result(line: Line<'static>, frames: &FrameRequester) {
    access(|state| state.activity = Some((Instant::now() + NOTICE_DURATION, line)));
    frames.schedule_frame();
}

pub(crate) fn show_completion(notice: InterruptionNotice, frames: &FrameRequester) {
    let Some(line) = notice.display_lines(u16::MAX).pop() else {
        // F6 can postpone the CLI restart after the daemon has already updated.
        access(|state| state.deferred = Some((notice, frames.clone())));
        return;
    };
    if let Some(id) = &notice.0
        && access(|state| state.last_turn.replace(id.clone()).as_ref() == Some(id))
    {
        return;
    }
    show_result(line, frames);
}

pub(crate) fn is_local_result(notice: &ForkNotice) -> bool {
    matches!(
        notice,
        ForkNotice::InstallFailed(_)
            | ForkNotice::ConfigRejected(_)
            | ForkNotice::CheckFailed(_)
            | ForkNotice::Unknown
            | ForkNotice::Outdated
            | ForkNotice::Ready(_)
    )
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
    let result = is_local_result(notice)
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

pub(crate) fn activity(frames: &FrameRequester) -> Option<Line<'static>> {
    access(|state| {
        let (deadline, line) = state.activity.as_ref()?;
        let now = Instant::now();
        if *deadline <= now {
            state.activity = None;
            return None;
        }
        // Earlier redraws can replace the pending frame, so request expiry on each draw.
        frames.schedule_frame_in(*deadline - now);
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
        show_completion(notice, &frames);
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
