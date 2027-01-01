//! [ag] Identify legacy guides by matching them to commands in the final request.

use super::UserInput;
use super::composition::INSTRUCTIONS_PREFIX;

// Older turns put each guide in a separate text item before the draft.
// A user can also quote a guide in the draft itself.
pub(in crate::chatwidget) fn visible_inputs(
    items: &[UserInput],
) -> impl Iterator<Item = &UserInput> {
    let draft = items.iter().enumerate().rev().find_map(|(index, item)| {
        if let UserInput::Text { text, .. } = item {
            Some((index, text))
        } else {
            None
        }
    });
    items.iter().enumerate().filter_map(move |(index, item)| {
        if let Some((last, request)) = draft
            && index < last
            && let UserInput::Text {
                text,
                text_elements,
            } = item
            && text_elements.is_empty()
            && let Some(label) = legacy_command_label(text)
            && crate::mcp_commands::mentions(request).any(|(mention, _)| mention == label)
        {
            return None;
        }
        Some(item)
    })
}

fn legacy_command_label(text: &str) -> Option<String> {
    let text = text.strip_suffix("\n\n")?;
    let guide = text.strip_prefix(INSTRUCTIONS_PREFIX).or_else(|| {
        let (_, body) = text.rsplit_once(crate::user_prompt::REQUEST_HEADING)?;
        body.strip_prefix('\n')?.strip_prefix(INSTRUCTIONS_PREFIX)
    })?;
    let (header, _) = guide.split_once(":\n")?;
    let (server, name) = header.split_once(':')?;
    Some(crate::mcp_commands::command_label(server, name))
}
