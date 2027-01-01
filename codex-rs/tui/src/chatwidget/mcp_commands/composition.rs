//! [ag] Insert command instructions before the editable request and adjust its byte ranges.

use super::UserInput;

pub(super) const INSTRUCTIONS_PREFIX: &str = "MCP instructions from ";

// Only MCP commands add text during attachment preparation. The draft comes later.
pub(in crate::chatwidget) fn split_prepared(
    prepared: Vec<UserInput>,
    items: &mut Vec<UserInput>,
    context: &mut String,
) {
    for item in prepared {
        match item {
            UserInput::Text { text, .. } => context.push_str(&text),
            other => items.push(other),
        }
    }
}

pub(in crate::chatwidget) fn apply_context(
    items: &mut Vec<UserInput>,
    ide_heading: Option<usize>,
    context: &str,
) -> Option<usize> {
    if context.is_empty() {
        return ide_heading;
    }
    let Some(offset) = ide_heading else {
        return Some(crate::user_prompt::apply_prompt_context_to_user_input(
            context, items,
        ));
    };
    // Share the IDE request heading so task references still precede the draft.
    for item in items {
        if let UserInput::Text {
            text,
            text_elements,
        } = item
        {
            text.insert_str(offset, context);
            for element in text_elements {
                element.byte_range.start += context.len();
                element.byte_range.end += context.len();
            }
            break;
        }
    }
    Some(offset + context.len())
}
