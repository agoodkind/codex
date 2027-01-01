//! [ag] Keep a delayed continuation with its original side chat.

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub enum Continuation {
    Stale,
    Busy,
    Ready,
}

impl Continuation {
    /// Recheck the source before reading input that may belong to a different chat.
    pub fn check<Id: Eq>(
        source: Id,
        displayed: Option<Id>,
        side_chat: bool,
        busy: impl FnOnce() -> bool,
    ) -> Self {
        if displayed != Some(source) || !side_chat {
            return Self::Stale;
        }
        if busy() {
            return Self::Busy;
        }
        Self::Ready
    }
}

pub enum LaunchError {
    Rejected(String),
    Unconfirmed(String),
}

pub struct Handoff {
    launch_error: Option<String>,
}

impl Handoff {
    /// Only a rejection permits opening the saved session in the current terminal.
    /// A launcher that stops responding may already have opened a second terminal.
    pub fn after_launch(result: Result<(), LaunchError>) -> Result<Self, String> {
        let launch_error = match result {
            Ok(()) => None,
            Err(LaunchError::Rejected(reason)) => return Err(reason),
            Err(LaunchError::Unconfirmed(reason)) => Some(reason),
        };
        Ok(Self { launch_error })
    }

    /// Confirmation supersedes an uncertain launch. Otherwise keep the first error.
    pub fn finish(self, confirmation: Result<(), String>) -> Result<(), String> {
        confirmation.map_err(|reason| self.launch_error.unwrap_or(reason))
    }
}

/// A saved session can confirm startup once its terminal accepts input.
#[derive(Default)]
pub struct Startup {
    acknowledged: bool,
}

impl Startup {
    pub fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    pub fn acknowledge<Id>(
        &mut self,
        thread: Option<Id>,
        configured: bool,
        read_only: bool,
        blocked: bool,
        disconnected: bool,
        updating: bool,
    ) -> Option<Id> {
        let id = thread?;
        if self.acknowledged || !configured || read_only || blocked || disconnected || updating {
            return None;
        }
        self.acknowledged = true;
        Some(id)
    }
}
