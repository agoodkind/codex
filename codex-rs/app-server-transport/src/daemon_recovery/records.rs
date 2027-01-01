use super::RecoverySnapshot;
use std::collections::BTreeSet;

// Old servers accept the array and skip this non-thread entry during best-effort
// restoration. Keeping metadata in the same atomic file avoids stale sidecars.
const INTERRUPTION_PREFIX: &str = "codex-interrupted-v1:";

pub(super) fn decode(mut loaded: BTreeSet<String>) -> RecoverySnapshot {
    let mut snapshot = RecoverySnapshot::default();
    loaded.retain(|entry| {
        if let Some(metadata) = entry.strip_prefix(INTERRUPTION_PREFIX) {
            if let Ok(saved) = serde_json::from_str::<RecoverySnapshot>(metadata) {
                snapshot = saved;
            }
            false
        } else {
            true
        }
    });
    snapshot.interrupted.retain(|id, _| loaded.contains(id));
    snapshot.reviews.retain(|id, _| loaded.contains(id));
    snapshot.loaded = loaded;
    snapshot
}

pub(super) fn encode(snapshot: &RecoverySnapshot) -> serde_json::Result<BTreeSet<String>> {
    let mut saved = snapshot.loaded.clone();
    if !snapshot.interrupted.is_empty() || !snapshot.reviews.is_empty() {
        saved.insert(format!(
            "{INTERRUPTION_PREFIX}{}",
            serde_json::to_string(snapshot)?
        ));
    }
    Ok(saved)
}
