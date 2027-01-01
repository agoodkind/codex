//! [ag] Preserve explicit choices while a summary streams and completes.

use codex_config::types::InlineReasoningMode;

pub(super) fn default_for(
    mode: InlineReasoningMode,
    toggled: bool,
    streaming: impl FnOnce() -> bool,
    newer_summary: impl FnOnce() -> bool,
) -> Option<bool> {
    if toggled {
        return None;
    }
    Some(match mode {
        InlineReasoningMode::Collapsed => false,
        InlineReasoningMode::CollapseOnCompletion => streaming(),
        InlineReasoningMode::LatestExpanded => !newer_summary(),
        InlineReasoningMode::Expanded | InlineReasoningMode::AlwaysExpanded => true,
    })
}
