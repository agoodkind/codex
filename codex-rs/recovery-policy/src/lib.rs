//! [ag] Select resume ownership, recovery actions and the settings to restore.

#[cfg(test)]
mod tests;

pub enum ResumeSource {
    Client,
    Daemon,
    Handoff,
}

impl ResumeSource {
    /// A registered recovery already owns its canonical ID.
    pub fn exclusive(self, forced: bool, registered: impl FnOnce() -> bool) -> bool {
        forced
            || match self {
                Self::Client => false,
                Self::Daemon => !registered(),
                Self::Handoff => true,
            }
    }
}

/// A handoff can explicitly clear a configured default, even with a model override.
pub fn restore_effort<T: Clone>(
    configured: &mut Option<T>,
    handoff: Option<&Option<T>>,
    cleared_in_history: bool,
) {
    if let Some(live) = handoff {
        configured.clone_from(live);
    } else if cleared_in_history {
        *configured = None;
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Checkpoint {
    SaveHistory,
    ReserveTemporary,
}

impl Checkpoint {
    pub fn select(
        has_parent: bool,
        non_root_agent: bool,
        ephemeral: bool,
        has_ticket: bool,
    ) -> Option<Self> {
        if has_parent || non_root_agent || ephemeral != has_ticket {
            return None;
        }
        Some(if ephemeral {
            Self::ReserveTemporary
        } else {
            Self::SaveHistory
        })
    }
}

/// A temporary conversation has no stored path. Only the current lease permits reattachment.
pub fn can_reattach<T: Eq>(has_path: bool, active_ticket: Option<T>, supplied: Option<T>) -> bool {
    !has_path && active_ticket.is_some() && active_ticket == supplied
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryOutcome {
    Started { turn_id: String },
    AlreadyRunning,
    Completed,
    Superseded,
    UserInterrupted,
    Ineligible,
    RetryableFailure,
    PermanentFailure,
}

impl RecoveryOutcome {
    pub fn failure(retryable: bool) -> Self {
        if retryable {
            Self::RetryableFailure
        } else {
            Self::PermanentFailure
        }
    }
}
