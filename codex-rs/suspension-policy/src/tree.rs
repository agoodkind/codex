//! [ag] Check turn readiness and account for every agent and unpublished result.

use crate::IdleUpdateBlocker;
use crate::PausedPrompt;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub enum PauseStatus {
    NotActive,
    Unsupported,
    Ready,
}

pub fn pause_status(
    expected_id: &str,
    running_id: &str,
    cancelled: bool,
    regular: bool,
    realtime: bool,
) -> PauseStatus {
    if running_id != expected_id || cancelled {
        return PauseStatus::NotActive;
    }
    if !regular || realtime {
        return PauseStatus::Unsupported;
    }
    PauseStatus::Ready
}

impl<Id> PausedPrompt<Id> {
    /// A command under review owns one startup and one approval.
    pub fn publications_match(&self, first: usize, second: impl FnOnce() -> usize) -> bool {
        let expected = usize::from(matches!(self, Self::Command));
        first == expected && second() == expected
    }

    /// Only a pending question can retain one tool result and its timeout.
    pub fn elicitations_match(
        &self,
        paused: impl FnOnce() -> bool,
        single_question: impl FnOnce() -> bool,
    ) -> bool {
        match self {
            Self::None => !paused(),
            _ => single_question(),
        }
    }
}

/// Each watcher waiting for an unfinished child owns a passive membership.
pub fn expected_members<'a, Id: Eq + 'a>(
    loaded: usize,
    waiting: &[Id],
    watchers: impl Iterator<Item = (&'a Id, &'a usize)>,
) -> usize {
    loaded
        + watchers
            .filter(|(id, _)| waiting.contains(id))
            .map(|(_, count)| *count)
            .sum::<usize>()
}

/// A pending report needs a parent that can reopen its writer after eviction.
pub fn expected_receipts<Id>(
    queued: usize,
    pending: impl IntoIterator<Item = (Id, usize)>,
    save_results: bool,
    mut can_reopen: impl FnMut(Id) -> bool,
) -> Result<usize, IdleUpdateBlocker> {
    let mut receipts = queued;
    for (parent, count) in pending {
        if !save_results || !can_reopen(parent) {
            return Err(IdleUpdateBlocker::PendingMail);
        }
        receipts += count;
    }
    Ok(receipts)
}
