use std::time::Duration;
use std::time::SystemTime;

// Managed settings can change without changing the user's file.
pub(super) const RECHECK: Duration = Duration::from_secs(60 * 60);
const MAX_REASON: usize = 600;

pub(super) fn valid<T: Eq>(
    now: SystemTime,
    checked: SystemTime,
    rejected_version: &str,
    requested_version: &str,
    rejected: T,
    current: impl FnOnce() -> T,
) -> bool {
    let recent = now.duration_since(checked).is_ok_and(|age| age < RECHECK);
    let same = rejected_version == requested_version && rejected == current();
    recent && same
}

// TOML parse errors quote the source line, which can contain a credential.
pub(super) fn reason(output: &str) -> String {
    let error = output
        .rfind("Error: ")
        .map_or(output, |start| &output[start + "Error: ".len()..]);
    let text = error
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && *line != "Caused by:"
                && *line != "failed to load bootstrap configuration"
                && !line
                    .trim_start_matches(|digit: char| digit.is_ascii_digit())
                    .trim_start()
                    .starts_with('|')
        })
        .collect::<Vec<_>>()
        .join(" ");
    text.chars().take(MAX_REASON).collect()
}
