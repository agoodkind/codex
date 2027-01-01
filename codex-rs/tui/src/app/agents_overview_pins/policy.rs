use codex_protocol::ThreadId;
use std::collections::HashMap;
use std::collections::HashSet;
use std::time::Duration;
use std::time::Instant;

pub(super) const BATCH: usize = 8;
pub(super) const BUDGET: Duration = Duration::from_secs(2);
const RECHECK: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(10);

pub(super) fn visible_device_pin(
    owned: bool,
    archived: bool,
    removed: bool,
    supported: impl FnOnce() -> bool,
) -> bool {
    owned && !archived && !removed && supported()
}

pub(super) fn next_check(now: Instant, success: bool) -> Instant {
    now + if success { RECHECK } else { RETRY }
}

/// Preserve display order while giving unstarted requests priority over timed out reads.
pub(super) fn lookups(
    checks: &mut HashMap<ThreadId, Instant>,
    ids: &[ThreadId],
    known: &HashSet<ThreadId>,
    listed: impl Fn(&ThreadId) -> bool,
    refresh_older_pins: bool,
    now: Instant,
) -> Vec<ThreadId> {
    let previous = std::mem::take(checks);
    let mut missing = Vec::new();
    for &id in ids {
        if listed(&id) {
            checks.insert(id, next_check(now, true));
            continue;
        }
        let due = previous.get(&id).copied().unwrap_or(now);
        if checks.insert(id, due).is_none() && (refresh_older_pins || due <= now) {
            missing.push(id);
        }
    }
    missing.sort_by_key(|id| (refresh_older_pins && known.contains(id), checks[id]));
    if !refresh_older_pins {
        missing.truncate(BATCH);
    }
    missing
}
