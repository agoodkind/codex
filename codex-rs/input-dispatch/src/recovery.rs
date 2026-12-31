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
