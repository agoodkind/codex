//! [ag] Fork state for the running turn: a pending mode change and its automatic suggestion.

use crate::chatwidget::ChatWidget;

impl ChatWidget {
    pub(in crate::chatwidget) fn finish_pending_reasoning(&mut self) {
        if codex_turn_stream::lifecycle::finish_reasoning(
            self.status_state.reasoning_resume_turn_id.is_some(),
            self.transcript.reasoning.live().is_some(),
        ) {
            self.on_agent_reasoning_final();
        }
    }
}

/// Fork state for the running turn: a pending mode change and its automatic suggestion.
#[derive(Debug, Default)]
pub(in crate::chatwidget) struct TurnForkState {
    pub(in crate::chatwidget) update_painted: std::cell::Cell<bool>,
    pub(in crate::chatwidget) recovery: Option<crate::chatwidget::daemon_recovery::Recovery>,
    pub(in crate::chatwidget) last_committed_user_input_turn_id: Option<String>,
    pub(in crate::chatwidget) pending_mode: Option<codex_protocol::config_types::ModeKind>,
    // Request at most one automatic suggestion per turn.
    pub(in crate::chatwidget) suggestion_requested: bool,
    pub(in crate::chatwidget) suggestion_summary:
        Option<codex_protocol::config_types::ReasoningSummary>,
}

impl TurnForkState {
    pub(in crate::chatwidget) fn record_committed_user_input(&mut self, turn_id: &str) {
        self.last_committed_user_input_turn_id = Some(turn_id.to_string());
    }
}
