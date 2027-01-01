//! [ag] Decide which daemon can restore chats and how to recover a failed handoff.

use std::time::Duration;

#[cfg(test)]
mod tests;

const RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(250), Duration::from_millis(500)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Starting,
    Routing,
    Restarting,
    Promoted,
    Reverting,
    Reverted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    RetryForward(Duration),
    ResumePromotion,
    Rollback,
}

/// The source can still own the public socket after an interrupted retirement.
#[derive(Debug, PartialEq, Eq)]
pub enum PublicOwner {
    Unclaimed,
    Predecessor,
    Unexpected,
}

impl PublicOwner {
    pub fn identify(source_pid: u32, active_pid: Option<u32>) -> Self {
        match active_pid {
            Some(pid) if pid == source_pid => Self::Predecessor,
            Some(_) => Self::Unexpected,
            None => Self::Unclaimed,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Promotion {
    Resume,
    SelectRelease,
    CheckMarker,
    RejectSelection,
}

impl Phase {
    pub fn can_recover_after_exit(self, recoverable: bool) -> bool {
        self == Self::Routing && recoverable
    }

    /// A public successor may have published its PID before recording completion.
    pub fn interrupted_promotion(
        self,
        public_successor: bool,
        previous_selected: bool,
    ) -> Promotion {
        match (self, public_successor, previous_selected) {
            (Self::Promoted, true, true) => Promotion::SelectRelease,
            (Self::Promoted, true, false) => Promotion::CheckMarker,
            (_, _, true) => Promotion::Resume,
            (_, _, false) => Promotion::RejectSelection,
        }
    }

    pub fn is_recovery_reader(
        self,
        recoverable: bool,
        source_pid: u32,
        successor_pid: u32,
        reader_pid: u32,
    ) -> bool {
        self == Self::Restarting
            && successor_pid == reader_pid
            && recoverable
            && source_pid != 0
            && successor_pid != 0
            && source_pid != successor_pid
    }

    pub fn shows_replacement(self, successor_pid: u32) -> bool {
        successor_pid != 0 && matches!(self, Self::Routing | Self::Restarting | Self::Promoted)
    }

    pub fn recovery(self, recoverable: bool, canceled: bool, attempts: usize) -> Recovery {
        if !recoverable || matches!(self, Self::Starting | Self::Reverting | Self::Reverted) {
            return Recovery::Rollback;
        }
        if !canceled && let Some(delay) = RETRY_DELAYS.get(attempts) {
            return Recovery::RetryForward(*delay);
        }
        match self {
            // A lost promotion reply does not authorize draining the new public server.
            Self::Promoted | Self::Restarting => Recovery::ResumePromotion,
            _ => Recovery::Rollback,
        }
    }
}

pub enum UpdateReservation<T> {
    Stopped,
    Idle(T),
    Successor,
}

impl<T> UpdateReservation<T> {
    pub fn running(permit: Option<T>) -> Self {
        match permit {
            Some(permit) => Self::Idle(permit),
            None => Self::Successor,
        }
    }
}

pub enum Installation<T> {
    Previous,
    Replacement(T),
}

pub fn exited_writer(key: Option<&str>, exited_ms: Option<u64>) -> Option<(&str, u64)> {
    Some((key?, exited_ms.filter(|time| *time > 0)?))
}
