//! [ag] Decide when to send input or preserve it during a server update.

pub mod queue_keys;
pub mod receipts;
pub mod recovery;
pub mod submission;
#[cfg(test)]
mod tests;
pub mod waiting;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    DirectEnter,
    QuestionAnswer,
    Prompt,
    StartupPrompt,
    InlinePlan,
    SafetyRecourse,
}

pub trait Backend {
    fn server_retiring(&self) -> bool;
    fn daemon_updating(&self) -> bool;
    fn queues_locally(&self) -> bool;
    fn workspace_pending(&self) -> bool;
    fn is_user_turn_pending_or_running(&self) -> bool;
}

pub trait Queue: Backend {
    fn generating_title(&self) -> bool;
    fn only_user_shell_commands_running(&self) -> bool;
    fn can_retry_update_steer(&self) -> bool;
    fn transfer(&self) -> Option<Transfer<'_>>;
}

pub enum Action<'a> {
    Plain(&'a str),
    Literal,
    Command,
    Shell,
}

impl Action<'_> {
    pub fn is_message(&self) -> bool {
        match self {
            Self::Literal => true,
            Self::Plain(text) => !text.starts_with('!'),
            Self::Command | Self::Shell => false,
        }
    }

    pub fn is_shell(&self) -> bool {
        matches!(self, Self::Shell) || matches!(self, Self::Plain(text) if text.starts_with('!'))
    }
}

/// Only the front message can transfer. An earlier submission still has priority.
pub struct Transfer<'a> {
    pub source: Source,
    pub unsent: bool,
    pub action: Action<'a>,
    pub preparing_images: bool,
    pub pending_start: bool,
    pub rejected_steers: bool,
}

impl Transfer<'_> {
    fn allowed(self) -> bool {
        self.source == Source::Prompt
            && self.unsent
            && !self.preparing_images
            && !self.pending_start
            && !self.rejected_steers
            && self.action.is_message()
    }
}

/// A retiring server cannot convert an unsent steer into a follow-up.
pub fn restore_steer(queue: &dyn Queue, ready: bool) -> bool {
    queue.server_retiring() && (!ready || queue.only_user_shell_commands_running())
}

pub fn can_run_queued(backend: &dyn Backend) -> bool {
    !backend.workspace_pending() && !backend.daemon_updating()
}

pub fn can_dispatch(queue: &dyn Queue) -> bool {
    if queue.generating_title() {
        return false;
    }
    if queue.queues_locally() || !queue.server_retiring() {
        return !queue.is_user_turn_pending_or_running() || queue.can_retry_update_steer();
    }
    queue.transfer().is_some_and(Transfer::allowed)
}

pub enum ComposerShortcut {
    VimSearch,
    HistorySearch,
    Stash,
    Normal,
}

pub fn composer_shortcut(
    history_search_active: bool,
    vim_search: impl FnOnce() -> bool,
    stash: impl FnOnce() -> bool,
) -> ComposerShortcut {
    if history_search_active {
        ComposerShortcut::HistorySearch
    } else if vim_search() {
        ComposerShortcut::VimSearch
    } else if stash() {
        ComposerShortcut::Stash
    } else {
        ComposerShortcut::Normal
    }
}

pub enum WorkspaceCommand {
    Local,
    VerifyWorkspace,
    VerifyWorkspaceWithoutArguments,
}

impl WorkspaceCommand {
    pub fn blocked(self, pending: bool, has_args: bool) -> bool {
        pending
            && match self {
                Self::Local => false,
                Self::VerifyWorkspace => true,
                Self::VerifyWorkspaceWithoutArguments => !has_args,
            }
    }
}

pub struct QueueReadiness {
    pub disconnected: bool,
    pub cloud_pending: bool,
    pub session_configured: bool,
    pub forking: bool,
    pub waiting_for_picker: bool,
    pub policy_violation: bool,
    pub submissions_paused: bool,
    pub model_refresh_pending: bool,
    pub rate_limit_recovery: bool,
    pub restoring_queue: bool,
    pub restoring_answers: bool,
    pub unconfirmed_messages: bool,
    pub blocked_input: bool,
}

impl QueueReadiness {
    pub fn can_drain(&self) -> bool {
        self.session_configured
            && !self.disconnected
            && !self.cloud_pending
            && !self.forking
            && !self.waiting_for_picker
            && !self.policy_violation
            && !self.submissions_paused
            && !self.model_refresh_pending
            && !self.rate_limit_recovery
            && !self.restoring_queue
            && !self.restoring_answers
            && !self.unconfirmed_messages
            && !self.blocked_input
    }
}
