//! [ag] The daemon can resume work before this terminal restarts.

use crate::cli_restart::RestartNotice;
use crate::history_cell::InterruptionNotice;
use codex_protocol::ThreadId;
use std::collections::HashMap;
#[cfg(not(test))]
use std::sync::Mutex;

#[derive(Default)]
struct State {
    notice: Option<RestartNotice>,
    pending: bool,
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
    access(|state| state.pending = pending);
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
