//! [ag] Decide when the CLI can restart based on focus, local input and postponement.

use std::time::Duration;
use std::time::Instant;

#[cfg(test)]
mod tests;

pub const QUIET: Duration = Duration::from_secs(10);
pub const POSTPONEMENT: Duration = Duration::from_secs(15 * 60);
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);
pub const TICKET_LIFETIME: Duration = Duration::from_secs(45);

/// A restart can proceed only from a local terminal that can preserve its view.
pub struct TerminalState {
    pub local_daemon: bool,
    pub offline: bool,
    pub read_only: bool,
    pub in_dot_room: bool,
    pub overlay_blocks_restart: bool,
    pub selecting_transcript: bool,
    pub editing_externally: bool,
}

impl TerminalState {
    pub fn allows_restart(&self) -> bool {
        self.local_daemon
            && (self.offline || !self.read_only)
            && !self.in_dot_room
            && !self.overlay_blocks_restart
            && !self.selecting_transcript
            && !self.editing_externally
    }
}

/// Allow another save request immediately for a different chat.
pub fn can_request_save<Id: Eq>(id: Id, previous: Option<(Id, Instant)>, now: Instant) -> bool {
    previous.is_none_or(|(previous, at)| previous != id || now >= at + POLL_INTERVAL)
}

/// A busy event store may still contain unsaved input.
#[derive(PartialEq, Eq)]
pub enum ParkedInput {
    Empty,
    Pending,
    Busy,
}

/// Save the active chat first. Temporary chats use a separate restart ticket.
pub fn persistence_target<Id: Eq + Copy, Rollout>(
    active: Id,
    temporary: bool,
    active_rollout: Rollout,
    mut parked: impl Iterator<Item = (Id, Rollout)>,
    resumable: impl Fn(Rollout) -> bool,
    input: impl Fn(Id) -> ParkedInput,
) -> Option<Id> {
    if !temporary && !resumable(active_rollout) {
        return Some(active);
    }
    parked.find_map(|(id, rollout)| {
        (id != active && !resumable(rollout) && input(id) != ParkedInput::Empty).then_some(id)
    })
}

pub fn can_replay_form(done: bool, pasting: bool, submitting: bool) -> bool {
    !done && !pasting && !submitting
}

/// Question forms compare full questions. MCP forms include the server in the key
/// and compare field IDs in order.
pub struct Form<Key, Fields> {
    pub key: Key,
    pub fields: Fields,
    pub answers: usize,
}

impl<Key, Fields> Form<Key, Fields>
where
    Key: PartialEq,
    Fields: IntoIterator,
    Fields::Item: PartialEq,
{
    pub fn can_restore<Saved>(self, saved: Form<Key, Saved>, current: usize) -> bool
    where
        Saved: IntoIterator<Item = Fields::Item>,
    {
        self.key == saved.key
            && self.answers == saved.answers
            && current < self.answers
            && self.fields.into_iter().eq(saved.fields)
    }
}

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

#[derive(Debug, PartialEq, Eq)]
pub enum Notice {
    Hidden,
    Countdown { remaining: u64, wake_at: Instant },
    Waiting,
    Keep,
}

#[derive(Debug, PartialEq, Eq)]
pub enum NextStep<Id> {
    Wait,
    Prepare(Id),
    Snapshot,
}

impl Progress {
    /// Keep the countdown visible while the daemon reconnects.
    pub fn notice(&self, focused: bool, waiting: bool) -> Notice {
        if !focused {
            return Notice::Hidden;
        }
        match self.status {
            Status::Postponed => Notice::Hidden,
            Status::Counting { wake_at } => Notice::Countdown {
                remaining: self.remaining,
                wake_at,
            },
            Status::Ready if waiting => Notice::Waiting,
            Status::Ready => Notice::Keep,
        }
    }

    /// Prepare unsaved chats during the countdown. Take a snapshot only after it expires.
    pub fn next_step<Id>(&self, unsaved_chat: Option<Id>) -> NextStep<Id> {
        if self.status == Status::Postponed {
            return NextStep::Wait;
        }
        if let Some(id) = unsaved_chat {
            return NextStep::Prepare(id);
        }
        if self.status == Status::Ready {
            return NextStep::Snapshot;
        }
        NextStep::Wait
    }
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
