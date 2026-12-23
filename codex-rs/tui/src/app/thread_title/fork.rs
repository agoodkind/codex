//! [ag] Fork additions to `thread_title`.

use super::*;

// [ag] Use the model context already available to the sampler.
pub(in crate::app) fn rename_prompt(current_title: Option<&str>) -> String {
    let change = current_title.map_or_else(String::new, |title| {
        format!(
            " Choose wording different from the current title {}.",
            json!(title)
        )
    });
    format!(
        "{} Prioritize the current task and latest substantive user request, even if earlier topics occupy most of the conversation.{change} Return only a JSON object with a single string field called title.",
        thread_title_instructions()
    )
}

// [ag] Review the topic without rewriting a recognizable title for style.
pub(in crate::app) fn review_prompt(current_title: &str) -> String {
    format!(
        "{}\nCurrent title: {}\n\
         Replace the current title if it breaks the format above, is inaccurate, or the main task \
         has changed. Replace a vague title when the task becomes clearer. Otherwise return the \
         current title exactly, even after follow-up questions or brief detours. \
         Return only a JSON object with a single string field called title.",
        thread_title_instructions(),
        json!(current_title)
    )
}
