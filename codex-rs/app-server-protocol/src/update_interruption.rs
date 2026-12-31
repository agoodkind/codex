//! [ag] Older clients recognize the exact interruption message, including its duration.

// [ag] Both live and replayed interruptions use the same saved explanation.
pub const UPGRADE_INTERRUPTION: &str =
    "Codex interrupted this turn to update the background server.";

// [ag] Save the elapsed time with the interruption so older history can replay it.
const DURATION_PREFIX: &str = " Interruption duration: ";

pub fn upgrade_interruption_message(elapsed_ms: u64) -> String {
    format!("{UPGRADE_INTERRUPTION}{DURATION_PREFIX}{elapsed_ms} ms.")
}

pub fn upgrade_interruption_ms(message: &str) -> Option<u64> {
    message
        .strip_prefix(UPGRADE_INTERRUPTION)?
        .strip_prefix(DURATION_PREFIX)?
        .strip_suffix(" ms.")?
        .parse()
        .ok()
}

const VERSION: &str = "Updated to version ";
const START: &str = ". Interruption started at Unix millisecond ";

pub fn recorded_message(version: &str, start_ms: Option<u64>, end_ms: u64) -> String {
    if let Some(start) = start_ms.filter(|start| *start <= end_ms) {
        let message = upgrade_interruption_message(end_ms - start);
        format!("{message}\n{VERSION}{version}{START}{start}.")
    } else {
        format!("{UPGRADE_INTERRUPTION}\n{VERSION}{version}.")
    }
}

// Keep the saved version out of the message that older terminals match.
pub(crate) fn split_details(mut message: String) -> (String, Option<String>) {
    if message.starts_with(UPGRADE_INTERRUPTION)
        && let Some((base, details)) = message.split_once('\n')
        && parse_details(details).is_some()
        && (base == UPGRADE_INTERRUPTION || upgrade_interruption_ms(base).is_some())
    {
        let details = details.to_owned();
        message.truncate(base.len());
        return (message, Some(details));
    }
    (message, None)
}

pub fn parse_details(details: &str) -> Option<(&str, Option<u64>)> {
    let text = details.strip_prefix(VERSION)?.strip_suffix('.')?;
    match text.split_once(START) {
        Some((version, start)) => Some((version, Some(start.parse().ok()?))),
        None => Some((text, None)),
    }
}
