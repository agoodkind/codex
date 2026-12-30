//! [ag] The daemon can resume work before this terminal restarts.

use crate::cli_restart::RestartNotice;
use codex_protocol::ThreadId;
use std::collections::HashMap;
#[cfg(not(test))]
use std::sync::Mutex;

#[derive(Default)]
struct State {
    notice: Option<RestartNotice>,
    pending: bool,
    turns: HashMap<ThreadId, String>,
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
