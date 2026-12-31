//! [ag] Decide whether a temporary chat can resume from its in-memory checkpoint.

#[cfg(test)]
mod tests;

pub fn can_capture(
    ephemeral: bool,
    has_writer: bool,
    hosted: bool,
    non_root: bool,
    has_parent: bool,
) -> bool {
    ephemeral && !has_writer && !hosted && (!non_root || has_parent)
}

pub struct Checkpoint {
    pub revision: u64,
    pub sequence: u64,
    pub turn: Option<String>,
}

impl Checkpoint {
    pub fn matches(&self, revision: u64, sequence: u64, turn: Option<&str>) -> bool {
        self.revision == revision && self.sequence == sequence && self.turn.as_deref() == turn
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChildHistory {
    Unchanged,
    RecordStatus(String),
}

pub fn child_history(active: bool, has_parent: bool, previous: Option<String>) -> ChildHistory {
    match previous {
        Some(turn) if !active && has_parent => ChildHistory::RecordStatus(turn),
        _ => ChildHistory::Unchanged,
    }
}

pub fn needs_wake_check(active: bool, pending_results: usize) -> bool {
    !active && pending_results > 0
}
