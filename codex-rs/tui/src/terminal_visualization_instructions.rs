use crate::legacy_core::config::Config;
use codex_features::Feature;

mod fork; // [ag] Explain how to present existing images in terminal replies.
#[cfg(test)]
pub(crate) use fork::IMAGE_INSTRUCTIONS;

pub(crate) const TERMINAL_VISUALIZATION_INSTRUCTIONS: &str = "\
- This surface is a terminal. When the formatting rules require a visual, include one in the final answer using compact ASCII diagrams, trees, timelines, or tables.
- Use tables for exact mappings or comparisons rather than collapsing known mappings into prose.
- Use trees for hierarchy or one-to-many relationships, and diagrams or timelines for sequence, change, or state transferred between records across event order.
- Use only ASCII characters in text diagrams. This restriction does not apply to embedded images.";

pub(crate) fn with_terminal_visualization_instructions(
    config: &Config,
    control_instructions: Option<String>,
) -> Option<String> {
    let ascii = config
        .features
        .enabled(Feature::TerminalVisualizationInstructions);
    let existing_instructions =
        control_instructions.or_else(|| config.developer_instructions.clone());
    Some(fork::with_images(existing_instructions.as_deref(), ascii))
}
