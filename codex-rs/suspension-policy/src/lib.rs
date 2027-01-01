//! [ag] Decide whether a server update can preserve pending prompts and agent mail.

pub mod checkpoint;
pub mod terminal;
pub mod tree;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleUpdateBlocker {
    ActiveTurn,
    BackgroundWork,
    LiveCommand,
    PendingMail,
    ActiveChild,
    OutstandingWrites,
    IncompleteHistory,
    ShuttingDown,
}

pub enum IdleUpdateTarget {
    Child,
    Cleanup,
    Transfer,
}

#[derive(Debug, PartialEq, Eq)]
pub enum IdleUpdateAction {
    ShutdownChild,
    CloseRoot { save_results: bool },
}

impl IdleUpdateTarget {
    /// A root checks its mailbox later, after it excludes new children.
    pub fn admit(
        self,
        active_turn: bool,
        child_has_mail: impl FnOnce() -> bool,
    ) -> Result<IdleUpdateAction, IdleUpdateBlocker> {
        if active_turn {
            return Err(IdleUpdateBlocker::ActiveTurn);
        }
        match self {
            Self::Child if child_has_mail() => Err(IdleUpdateBlocker::PendingMail),
            Self::Child => Ok(IdleUpdateAction::ShutdownChild),
            Self::Cleanup => Ok(IdleUpdateAction::CloseRoot {
                save_results: false,
            }),
            Self::Transfer => Ok(IdleUpdateAction::CloseRoot { save_results: true }),
        }
    }
}

#[derive(Clone, Copy)]
pub struct PendingMail {
    pub awaits_result_write: bool,
    pub trigger_turn: bool,
    pub has_injected_input: bool,
}

impl PendingMail {
    pub fn can_save(self) -> bool {
        self.awaits_result_write && !self.trigger_turn && !self.has_injected_input
    }
}

/// A mixed queue must retain every message in delivery order.
pub fn saved_result_count(
    mut mail: impl ExactSizeIterator<Item = PendingMail>,
    save_results: bool,
) -> Option<usize> {
    let count = mail.len();
    if !save_results {
        return (count == 0).then_some(0);
    }
    mail.all(PendingMail::can_save).then_some(count)
}

/// The session checks each registry under its own lock.
pub trait PendingPrompts {
    type Id;

    fn questions_empty(&self) -> bool;
    fn permissions_empty(&self) -> bool;
    fn only_question(&self, id: Self::Id) -> bool;
    fn only_permission(&self, id: Self::Id) -> bool;
}

pub enum PausedPrompt<Id> {
    Input(Id),
    Permissions(Id),
    Command,
    None,
}

impl<Id> PausedPrompt<Id> {
    pub fn matches(self, prompts: &impl PendingPrompts<Id = Id>) -> bool {
        match self {
            Self::Permissions(id) => prompts.only_permission(id) && prompts.questions_empty(),
            Self::Input(id) => prompts.only_question(id) && prompts.permissions_empty(),
            Self::Command | Self::None => prompts.questions_empty() && prompts.permissions_empty(),
        }
    }
}

pub fn recovery_candidate(
    regular_turn: bool,
    cancelled: impl FnOnce() -> bool,
    input_recorded: impl FnOnce() -> bool,
) -> bool {
    regular_turn && !cancelled() && input_recorded()
}

pub fn recoverable_environment(registrations: usize) -> bool {
    registrations == 1
}
