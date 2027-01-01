//! [ag] Select the chats a replacement daemon can inspect for interrupted work.

use codex_protocol::ThreadId;
use std::collections::BTreeSet;
use std::collections::HashSet;

#[cfg(test)]
mod tests;

pub struct RecoveryPlan {
    pub inspect: Vec<String>,
    pub pending: BTreeSet<String>,
}

/// Keep journal order and append chats that only have pending approvals.
pub fn select(
    owners: &HashSet<String>,
    mut journal: Vec<String>,
    approvals: Vec<String>,
) -> RecoveryPlan {
    journal.retain(|id| !owners.contains(id) && ThreadId::from_string(id).is_ok());
    let mut pending: BTreeSet<_> = journal.iter().cloned().collect();
    for id in approvals {
        if !owners.contains(&id) && pending.insert(id.clone()) {
            journal.push(id);
        }
    }
    RecoveryPlan {
        inspect: journal,
        pending,
    }
}

/// Reject alternate spellings that could bypass the transferred thread check.
pub fn history_thread(
    id: &str,
    transferred: &HashSet<String>,
) -> Result<Option<ThreadId>, uuid::Error> {
    let thread = ThreadId::from_string(id)?;
    if transferred.contains(id) || thread.to_string() != id {
        return Ok(None);
    }
    Ok(Some(thread))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestartSnapshot {
    Private,
    Pending,
    Saved,
}

impl RestartSnapshot {
    pub fn at_startup(public_owner: bool) -> Self {
        if public_owner {
            Self::Pending
        } else {
            Self::Private
        }
    }

    pub fn should_save(self, stopping: bool, active_admissions: usize) -> bool {
        self == Self::Pending && stopping && active_admissions == 0
    }

    pub fn may_exit(self, forced: bool) -> bool {
        forced || self != Self::Pending
    }
}

pub fn is_bridge_resume(id: &str) -> bool {
    let Some(raw) = id.strip_prefix("resume:") else {
        return false;
    };
    uuid::Uuid::parse_str(raw).is_ok_and(|id| {
        id.get_version_num() == 7
            && id.get_variant() == uuid::Variant::RFC4122
            && id.to_string() == raw
    })
}

pub fn suppress_thread_closed(thread_closed: bool, retiring: impl FnOnce() -> bool) -> bool {
    thread_closed && retiring()
}
