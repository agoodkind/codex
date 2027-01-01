//! [ag] Reconcile pending mode changes and reasoning after a turn starts or resumes.

pub fn mode_at_start<Mode>(
    pending: Option<Mode>,
    awaiting_start: bool,
    running_or_admitted: bool,
) -> Option<Mode> {
    pending.filter(|_| awaiting_start && !running_or_admitted)
}

/// A late acknowledgment cannot clear a newer choice.
pub fn settle_mode<Mode: PartialEq>(pending: &mut Option<Mode>, acknowledged: &Mode) {
    if pending.as_ref() == Some(acknowledged) {
        *pending = None;
    }
}

pub struct ResumedReasoning<'a> {
    pub turn: &'a str,
    pub item: Option<&'a str>,
}

impl ResumedReasoning<'_> {
    pub fn finish_before(&self, turn: &str, item: &str, user_message: bool) -> bool {
        self.turn == turn && !user_message && self.item != Some(item)
    }

    pub fn accepts_update(&self, turn: &str, delegated: impl FnOnce() -> bool) -> bool {
        self.turn == turn && !delegated()
    }
}

pub fn finish_reasoning(resuming: bool, live: bool) -> bool {
    resuming || live
}

#[cfg(test)]
mod tests;
