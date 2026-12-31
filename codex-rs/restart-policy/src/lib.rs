//! [ag] Decide when the CLI can restart based on focus, local input and postponement.

use std::time::Duration;
use std::time::Instant;

#[cfg(test)]
mod tests;

pub const QUIET: Duration = Duration::from_secs(10);
pub const POSTPONEMENT: Duration = Duration::from_secs(15 * 60);
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
pub const TICKET_LIFETIME: Duration = Duration::from_secs(45);

/// The event loop samples these conditions before it waits for the next event.
pub struct Readiness {
    pub can_read_terminal: bool,
    pub draw_only: bool,
    pub startup_input_blocked: bool,
    pub has_pending_app_events: bool,
    pub waiting_for_initial_session_configured: bool,
    pub pending_draft: bool,
}

impl Readiness {
    /// End the restart pause only when the restored chat can accept input.
    pub fn accepts_input(&self, offline: bool) -> bool {
        self.can_read_terminal && !self.draw_only && !self.startup_input_blocked && !offline
    }

    /// A pending draft, session change or input drain can invalidate a restart snapshot.
    pub fn can_snapshot(&self, starting_thread: bool, draining_input: bool) -> bool {
        self.can_read_terminal
            && !self.has_pending_app_events
            && !self.waiting_for_initial_session_configured
            && !self.pending_draft
            && !starting_thread
            && !draining_input
    }
}

pub enum Input {
    Postpone,
    Activity,
    FocusLost,
    FocusGained,
}

pub struct Countdown {
    deadline: Instant,
    postponed: bool,
    unfocused: bool,
}

pub struct Progress {
    pub remaining: u64,
    pub status: Status,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Postponed,
    Counting { wake_at: Instant },
    Ready,
}

impl Countdown {
    pub fn start(now: Instant) -> Self {
        Self {
            deadline: now + QUIET,
            postponed: false,
            unfocused: false,
        }
    }

    /// Only the first postponement consumes the terminal input.
    pub fn input(&mut self, event: Input, now: Instant) -> bool {
        if self.postponed {
            return false;
        }
        match event {
            Input::Postpone => {
                self.deadline = now + POSTPONEMENT;
                self.postponed = true;
                return true;
            }
            Input::Activity => self.deadline = now + QUIET,
            Input::FocusLost => self.unfocused = true,
            Input::FocusGained => self.focus(now, true),
        }
        false
    }

    fn focus(&mut self, now: Instant, focused: bool) {
        if focused && self.unfocused && !self.postponed {
            self.deadline = now + QUIET;
        }
        self.unfocused = !focused;
    }

    pub fn poll(&mut self, now: Instant, focused: bool) -> Progress {
        self.focus(now, focused);
        if self.postponed && now >= self.deadline {
            self.postponed = false;
            self.deadline = now + QUIET;
        }
        // Round whole milliseconds up for the countdown. The wake time keeps full precision.
        let remaining = self
            .deadline
            .saturating_duration_since(now)
            .as_millis()
            .div_ceil(1000) as u64;
        let status = if self.postponed {
            Status::Postponed
        } else if !focused || remaining == 0 {
            Status::Ready
        } else {
            Status::Counting {
                wake_at: self.deadline.min(now + POLL_INTERVAL),
            }
        };
        Progress { remaining, status }
    }
}
