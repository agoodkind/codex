use super::TERMINAL_VISUALIZATION_INSTRUCTIONS;
use codex_context_fragments::SideConversationPolicy;

#[cfg(test)]
mod tests;

pub(crate) const IMAGE_INSTRUCTIONS: &str = "When presenting an existing local image, prefer showing it inline using Markdown, for example `![Screenshot](/absolute/path/to/screenshot.png)`. Use meaningful alt text. Do not generate an image solely to illustrate a response. Do not repeat images that Codex has already displayed.";

pub(super) fn with_images(existing: Option<&str>, ascii: bool) -> String {
    let existing = existing.unwrap_or_default();
    // The main chat removes the side policy by matching the end of the instructions.
    for policy in [
        SideConversationPolicy::Temporary,
        SideConversationPolicy::Attached,
    ] {
        if let Some(prefix) = existing.strip_suffix(&policy.instructions(None)) {
            let main = append_guidance(prefix.trim_end(), ascii);
            return policy.instructions(Some(&main));
        }
    }
    append_guidance(existing, ascii)
}

fn append_guidance(existing: &str, ascii: bool) -> String {
    let mut sections = Vec::new();
    if !existing.trim().is_empty() {
        sections.push(existing);
    }
    if ascii && !existing.contains(TERMINAL_VISUALIZATION_INSTRUCTIONS) {
        sections.push(TERMINAL_VISUALIZATION_INSTRUCTIONS);
    }
    if !existing.contains(IMAGE_INSTRUCTIONS) {
        sections.push(IMAGE_INSTRUCTIONS);
    }
    sections.join("\n\n")
}
