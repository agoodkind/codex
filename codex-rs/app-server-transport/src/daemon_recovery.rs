//! Shared on-disk candidate set for managed daemon restarts.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use codex_utils_path::write_atomically;
use serde::Deserialize;
use serde::Serialize;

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

#[derive(Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct RecoverySnapshot {
    // [ag] Private daemon transfers include the loaded IDs. Older files store them separately.
    #[serde(default)]
    pub loaded: BTreeSet<String>,
    pub interrupted: BTreeMap<String, InterruptedTurn>,
    /// [ag] An idle parent can review interrupted child work on its next turn.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reviews: BTreeMap<String, UpgradeContext>,
}

impl RecoverySnapshot {
    // [ag] Exclude threads that finished a live transfer after the snapshot.
    pub fn retain_threads(&mut self, ids: &std::collections::HashSet<String>) {
        self.loaded.retain(|id| ids.contains(id));
        self.interrupted.retain(|id, _| self.loaded.contains(id));
        self.reviews.retain(|id, _| self.loaded.contains(id));
    }
}

/// [ag] These observations help the model verify previous work without repeating requests.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct UpgradeContext {
    pub update_id: String,
    pub thread_id: String,
    pub settings: serde_json::Value,
    pub operations: Vec<serde_json::Value>,
    pub children: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InterruptedTurn {
    pub turn_id: String,
    /// Caller-assigned ID recorded on the interrupted turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_turn_id: Option<String>,
    pub output_schema: Option<serde_json::Value>,
    pub service_tier: Option<String>,
    pub cyber_access_program: Option<codex_protocol::turn_input::CyberAccessProgram>,
    /// Only local execution with thread-owned configuration can continue automatically.
    /// Older snapshots without this identity are reloaded without continuation.
    pub local_environment: Option<codex_app_server_protocol::ThreadEnvironment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<UpgradeContext>,
}

// Old servers accept the array and skip this non-thread entry during best-effort
// restoration. Keeping metadata in the same atomic file avoids stale sidecars.
const INTERRUPTION_PREFIX: &str = "codex-interrupted-v1:";

pub fn read_snapshot(path: &Path) -> io::Result<RecoverySnapshot> {
    let mut loaded: BTreeSet<String> = match std::fs::read(path) {
        Ok(contents) => serde_json::from_slice(&contents).map_err(io::Error::other)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(RecoverySnapshot::default()),
        Err(err) => return Err(err),
    };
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
    Ok(snapshot)
}

pub fn read_candidates(path: &Path) -> io::Result<BTreeSet<String>> {
    Ok(read_snapshot(path)?.loaded)
}

pub fn write_candidates(path: &Path, candidates: &BTreeSet<String>) -> io::Result<()> {
    write_snapshot(
        path,
        &RecoverySnapshot {
            loaded: candidates.clone(),
            ..Default::default()
        },
    )
}

pub fn write_snapshot(path: &Path, snapshot: &RecoverySnapshot) -> io::Result<()> {
    let mut saved = snapshot.loaded.clone();
    if !snapshot.interrupted.is_empty() || !snapshot.reviews.is_empty() {
        saved.insert(format!(
            "{INTERRUPTION_PREFIX}{}",
            serde_json::to_string(snapshot).map_err(io::Error::other)?
        ));
    }
    write_atomically(
        path,
        &serde_json::to_string(&saved).map_err(io::Error::other)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_cutover_keeps_only_untransferred_threads() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("snapshot");
        let mut saved = RecoverySnapshot::default();
        for id in ["finished", "pending"] {
            saved.loaded.insert(id.into());
            saved.reviews.insert(
                id.into(),
                UpgradeContext {
                    thread_id: id.into(),
                    update_id: "update-1".into(),
                    settings: serde_json::json!({}),
                    operations: Vec::new(),
                    children: vec![serde_json::json!({"interrupted": true})],
                },
            );
        }
        let bytes = serde_json::to_vec(&saved)?;
        let mut received: RecoverySnapshot = serde_json::from_slice(&bytes)?;
        assert_eq!(received, saved);
        received.retain_threads(&["pending".to_owned()].into());
        write_snapshot(&path, &received)?;
        let restored = read_snapshot(&path)?;
        assert_eq!(restored.loaded, ["pending".to_owned()].into());
        assert_eq!(restored.reviews.len(), 1);
        assert_eq!(restored.reviews["pending"].update_id, "update-1");
        Ok(())
    }
}
