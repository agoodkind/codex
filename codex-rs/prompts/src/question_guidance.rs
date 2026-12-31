//! [ag] Adjust built-in question guidance before Codex hashes the prompt for a turn.

const PICKER: &str = "When a decision requires user input and `request_user_input` is available, use it and wait for the answer. Ask one question at a time. Never assume an answer based on elapsed time.";

/// Only apply this to Codex's own templates. Preserve custom instructions verbatim.
fn instructions(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.contains("request_user_input_async")
            || line.starts_with("Use the `request_user_input` tool only for optional questions")
        {
            result.push_str(PICKER);
            if line.ends_with('\n') {
                result.push('\n');
            }
        } else if line.starts_with("If `request_user_input` returns no answers,")
            || line.starts_with("If explicit user input is required for another reason")
            || line
                .trim_start()
                .starts_with("* If unanswered, proceed with the recommended option")
        {
            continue;
        } else if line.contains("non-blocking questions") {
            result.push_str(&line.replace(
                "partial updates, partial results, or non-blocking questions",
                "partial updates and partial results",
            ));
        } else {
            result.push_str(line);
        }
    }
    result
}

pub fn persistent_instructions(text: &str) -> String {
    text.replace(
        "use `functions.send_message_to_user_async` when available, or commentary otherwise,",
        "use commentary",
    ).replace(
        "Keep unanswered questions pending; continue useful authorized work that does not depend on the answer, or wait quietly.",
        "Wait for an answer before continuing.",
    )
}

#[cfg(test)]
mod tests;

/// The caller checks catalog and instruction provenance before changing a bundled prompt.
pub fn apply(text: &mut String, update_plan: bool, blocking_only: bool) {
    if !update_plan {
        *text = crate::without_update_plan_instructions(text);
    }
    if blocking_only {
        *text = instructions(text);
    }
}
