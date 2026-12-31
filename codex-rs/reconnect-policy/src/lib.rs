//! [ag] Decide when a reconnect can wait for the previous daemon to release a chat.

use std::time::Duration;

#[cfg(test)]
mod tests;

const MAX_DELAY: Duration = Duration::from_secs(8);

pub fn retry_delays() -> impl Iterator<Item = Duration> {
    [0, 1, 2, 4]
        .into_iter()
        .map(Duration::from_secs)
        .chain(std::iter::repeat(MAX_DELAY))
}

/// A chat key identifies both the backend and the conversation.
pub struct Handoff<Key> {
    local_chat: Option<Key>,
    updating: bool,
}

impl<Key: Eq> Handoff<Key> {
    pub fn new(local_chat: Option<Key>, previous: Option<Key>) -> Self {
        let updating = local_chat.is_some() && local_chat == previous;
        Self {
            local_chat,
            updating,
        }
    }

    /// A daemon may refuse a resume before the client receives its update notice.
    pub fn refused_by_update(&mut self) {
        self.updating = self.local_chat.is_some();
    }

    /// Leave time for a full retry. An active writer alone cannot extend the deadline.
    pub fn retry_writer(&self, remaining: Duration) -> bool {
        self.updating && remaining > MAX_DELAY
    }

    pub fn timed_out(self) -> Option<Key> {
        self.local_chat.filter(|_| self.updating)
    }
}

pub enum OwnerChange<'a> {
    Daemon {
        updating: bool,
    },
    Thread {
        id: &'a str,
        updating: bool,
        retiring: bool,
    },
}

impl OwnerChange<'_> {
    /// Only the requested chat or the whole daemon can end the wait early.
    pub fn ready_for(self, thread: &str) -> bool {
        match self {
            Self::Daemon { updating } => !updating,
            Self::Thread {
                id,
                updating,
                retiring,
            } => id == thread && !updating && !retiring,
        }
    }
}
