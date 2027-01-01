//! [ag] Decide when a reconnect can wait for the previous daemon to release a chat.

use std::time::Duration;

pub mod cloud; // [ag]
pub mod provisional; // [ag]

#[cfg(test)]
mod tests;

const MAX_DELAY: Duration = Duration::from_secs(8);

/// Only live chats on the selected daemon can ask it to recover their active turns.
pub struct Chat<Backend> {
    pub live: bool,
    pub archived: bool,
    pub owner: Option<Backend>,
    pub parent_owned: bool,
    pub temporary: bool,
}

impl<Backend: Eq> Chat<Backend> {
    pub fn can_recover(self, backend: Backend) -> bool {
        self.live
            && !self.archived
            && self.owner.is_none_or(|owner| owner == backend)
            && !self.parent_owned
            && !self.temporary
    }
}

pub fn recovery_turn<'a>(
    active: Option<&'a str>,
    interrupting: Option<&str>,
    read_only: bool,
) -> Option<&'a str> {
    active.filter(|id| !read_only && Some(*id) != interrupting)
}

pub fn can_restore_forms<Key: Eq>(
    saved: Key,
    displayed: Option<Key>,
    read_only: bool,
    provider_restricted: bool,
) -> bool {
    displayed == Some(saved) && !read_only && !provider_restricted
}

/// A retry can resume a conversation or reload the overview without a chat.
pub enum RetryTarget {
    Conversation { has_chat: bool },
    Overview,
}

pub struct Retry {
    pub offline: bool,
    pub failed: bool,
    pub recovering: bool,
    pub target: Option<RetryTarget>,
}

impl Retry {
    pub fn available(&self) -> bool {
        self.offline
            && (self.failed || self.recovering)
            && match self.target {
                Some(RetryTarget::Conversation { has_chat }) => has_chat,
                Some(RetryTarget::Overview) => true,
                None => false,
            }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Recovery {
    Ignore,
    Continue,
    ShowNotice,
    BeginHandoff,
}

/// A stale timeout cannot replace a different chat's launch options.
pub fn after_timeout<Key: Eq + Copy>(
    key: Key,
    selected: Option<Key>,
    recovering: Option<Key>,
    deferred_resume: bool,
) -> Recovery {
    if selected != Some(key) {
        Recovery::Ignore
    } else if recovering == Some(key) {
        Recovery::Continue
    } else if deferred_resume {
        Recovery::ShowNotice
    } else {
        Recovery::BeginHandoff
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResumeAction<Provider> {
    WaitForOwner,
    RetryWriter,
    ExternalWriter,
    ReadHistory(Provider),
}

/// The client identifies server errors without exposing transport details to the policy.
pub trait ResumeError {
    type Provider;

    fn blocked_by_update(&self) -> bool;
    fn active_writer(&self) -> bool;
    fn provider_error(&self) -> Option<Self::Provider>;
}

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

    pub fn on_error<E: ResumeError>(
        &mut self,
        error: E,
        remaining: impl FnOnce() -> Duration,
    ) -> Option<ResumeAction<E::Provider>> {
        if self.local_chat.is_some() {
            if error.blocked_by_update() {
                self.refused_by_update();
                return Some(ResumeAction::WaitForOwner);
            }
            if error.active_writer() {
                return Some(if self.retry_writer(remaining()) {
                    ResumeAction::RetryWriter
                } else {
                    ResumeAction::ExternalWriter
                });
            }
        }
        error.provider_error().map(ResumeAction::ReadHistory)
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

#[derive(Debug, PartialEq, Eq)]
pub enum OfflineNotice {
    Recovering,
    Retry,
    DaemonUpdate,
    Failed,
    Reconnecting,
}

pub fn offline_notice(
    recovering: bool,
    retry_available: impl FnOnce() -> bool,
    daemon_updating: impl FnOnce() -> bool,
    failed: bool,
) -> OfflineNotice {
    if recovering {
        OfflineNotice::Recovering
    } else if retry_available() {
        OfflineNotice::Retry
    } else if daemon_updating() && !failed {
        OfflineNotice::DaemonUpdate
    } else if failed {
        OfflineNotice::Failed
    } else {
        OfflineNotice::Reconnecting
    }
}

#[derive(Clone, Copy)]
pub enum StartupInput {
    RestoreDraft,
    PreserveSubmission,
}

impl StartupInput {
    pub fn after_rejected_start(already_reconnecting_for_startup: bool) -> Self {
        if already_reconnecting_for_startup {
            Self::RestoreDraft
        } else {
            Self::PreserveSubmission
        }
    }

    pub fn preserves_submission(self) -> bool {
        matches!(self, Self::PreserveSubmission)
    }
}

pub struct PlanForm<'a> {
    pub plan_mode: bool,
    pub busy: bool,
    pub followups: bool,
    pub read_only: bool,
    pub active_view: bool,
    pub current_turn: Option<&'a str>,
    pub current_markdown: Option<&'a str>,
}

impl PlanForm<'_> {
    pub fn can_restore(&self, turn: Option<&str>, markdown: Option<&str>) -> bool {
        self.plan_mode
            && !self.busy
            && !self.followups
            && !self.read_only
            && !self.active_view
            && self.current_turn.is_none_or(|id| Some(id) == turn)
            && self
                .current_markdown
                .is_none_or(|plan| Some(plan) == markdown)
    }
}

pub enum CloudRecoveryFailure {
    ConnectionInterrupted,
    ReplyPending,
    InstallationInterrupted,
    Terminal,
}

impl CloudRecoveryFailure {
    pub fn can_retry(self) -> bool {
        matches!(
            self,
            Self::ConnectionInterrupted | Self::ReplyPending | Self::InstallationInterrupted
        )
    }
}

pub fn can_drain_after_update(updating: bool, offline: bool, selected_backend: bool) -> bool {
    !updating && !offline && selected_backend
}

pub fn ignore_close_during_update(retiring: bool, updating: bool) -> bool {
    retiring || updating
}
