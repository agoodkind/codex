use codex_protocol::config_types::CollaborationModeMask;
use codex_protocol::config_types::ModeKind;

// Core selects the coordinator instructions for each model request.
pub(super) fn presets() -> impl IntoIterator<Item = CollaborationModeMask> {
    ModeKind::DELEGATION_MODES.map(|mode| CollaborationModeMask {
        name: mode.display_name().to_string(),
        mode: Some(mode),
        model: None,
        reasoning_effort: None,
        developer_instructions: Some(None),
    })
}
