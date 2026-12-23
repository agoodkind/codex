//! [ag] Fork state for the running turn: a pending mode change and its automatic suggestion.

use super::*;

/// Fork state for the running turn: a pending mode change and its automatic suggestion.
#[derive(Debug, Default)]
pub(in crate::chatwidget) struct TurnForkState {
    pub(in crate::chatwidget) pending_mode: Option<codex_protocol::config_types::ModeKind>,
    // Request at most one automatic suggestion per turn.
    pub(in crate::chatwidget) suggestion_requested: bool,
    pub(in crate::chatwidget) suggestion_summary:
        Option<codex_protocol::config_types::ReasoningSummary>,
}
