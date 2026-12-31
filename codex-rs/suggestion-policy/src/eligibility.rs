//! [ag] Decide whether to request an automatic suggestion for a live or restored chat.

pub enum TurnPhase {
    Finished,
    Interrupted,
    Running,
}

pub struct Eligibility {
    pub inherited: bool,
    pub workspace_pending: bool,
    pub requested: bool,
    pub has_suggestion: bool,
    pub enabled: bool,
    pub composer_enabled: bool,
    pub busy: bool,
    pub read_only: bool,
    pub blocks_direct_input: bool,
    pub queued: bool,
}

impl Eligibility {
    pub fn can_suggest(&self, turn_id: Option<&str>, status: Option<TurnPhase>) -> bool {
        let eligible = match (turn_id, status) {
            (Some(_), Some(TurnPhase::Finished)) => true,
            (None, None) => self.inherited,
            _ => false,
        };
        eligible
            && !self.workspace_pending
            && !self.requested
            && !self.has_suggestion
            && self.enabled
            && self.composer_enabled
            && !self.busy
            && !self.read_only
            && !self.blocks_direct_input
            && !self.queued
    }
}
