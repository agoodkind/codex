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

impl Phase {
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
