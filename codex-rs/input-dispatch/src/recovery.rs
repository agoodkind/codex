//! [ag] Preserve the target of an unconfirmed steer and keep commands separate from messages.

use super::Action;
use super::Source;

#[cfg(test)]
mod tests;

pub enum Receipt {
    Unconfirmed(String),
    HeldSteer { client_id: String, turn_id: String },
}

/// A local steer can settle on its original turn before the replacement reconnects.
pub fn restore(client_id: String, turn: Option<String>, cloud: bool) -> Receipt {
    match turn {
        Some(turn_id) if !cloud => Receipt::HeldSteer { client_id, turn_id },
        _ => Receipt::Unconfirmed(client_id),
    }
}

pub fn can_combine(
    source: Source,
    action: Action<'_>,
    unsent: bool,
    prepared_images: bool,
) -> bool {
    matches!(source, Source::Prompt | Source::DirectEnter)
        && unsent
        && !prepared_images
        && action.is_message()
}

#[derive(Debug, PartialEq, Eq)]
pub enum FollowUps {
    Recover,
    Send,
    Combine,
}

pub struct Interruption {
    pub requested: bool,
    pub user_interrupted: bool,
    pub disconnected: bool,
    pub cloud: bool,
    pub combine: bool,
}

impl Interruption {
    /// Only an explicit interruption can release a local queue for immediate submission.
    pub fn follow_ups(self) -> FollowUps {
        if !self.requested || !self.user_interrupted || self.disconnected || self.cloud {
            return FollowUps::Recover;
        }
        if self.combine {
            FollowUps::Combine
        } else {
            FollowUps::Send
        }
    }
}

pub fn send_interrupted_draft(
    retry: bool,
    has_draft: impl FnOnce() -> bool,
    user_interrupt: bool,
    disconnected: bool,
    cloud: bool,
) -> bool {
    retry && has_draft() && user_interrupt && !disconnected && !cloud
}

pub fn attached_cloud_retry_turn<'a>(
    source: super::Source,
    disconnected: bool,
    retrying_steers: bool,
    cloud_idle_check: Option<&'a str>,
    current_turn: Option<&str>,
) -> Option<&'a str> {
    cloud_idle_check.filter(|turn| {
        !disconnected
            && !retrying_steers
            && source == super::Source::Prompt
            && Some(*turn) == current_turn
    })
}

pub enum SnapshotDelivery<Id> {
    Unconfirmed(Id),
    Unsent,
}

pub fn snapshot_dispatch<Id>(receipt: Option<Id>) -> SnapshotDelivery<Id> {
    match receipt {
        Some(id) => SnapshotDelivery::Unconfirmed(id),
        None => SnapshotDelivery::Unsent,
    }
}
