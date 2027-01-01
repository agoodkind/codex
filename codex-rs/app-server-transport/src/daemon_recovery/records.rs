use super::InterruptedTurn;
use super::RecoverySnapshot;
use super::UpgradeContext;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::io;

// Old servers accept the array and skip this non-thread entry during best-effort
// restoration. Keeping metadata in the same atomic file avoids stale sidecars.
const INTERRUPTION_PREFIX: &str = "codex-interrupted-v1:";
const INTERRUPTION_NAMESPACE: &str = "codex-interrupted-";

#[derive(Serialize)]
struct SavedRecoveryV1<'a> {
    loaded: &'a BTreeSet<String>,
    interrupted: &'a BTreeMap<String, InterruptedTurn>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    reviews: &'a BTreeMap<String, UpgradeContext>,
}

#[derive(Deserialize)]
struct ReadRecoveryV1 {
    interrupted: BTreeMap<String, Value>,
    #[serde(default)]
    reviews: Value,
}

fn decode_reviews(reviews: Value) -> BTreeMap<String, UpgradeContext> {
    let mut decoded = BTreeMap::new();
    match reviews {
        Value::Object(records) => {
            for (id, record) in records {
                match serde_json::from_value(record) {
                    Ok(review) => {
                        decoded.insert(id, review);
                    }
                    Err(_) => tracing::warn!(
                        "Codex could not restore an optional interrupted work review."
                    ),
                }
            }
        }
        Value::Null => {}
        _ => tracing::warn!("Codex could not restore optional interrupted work reviews."),
    }
    decoded
}

fn decode_turn(mut record: Value) -> serde_json::Result<InterruptedTurn> {
    let upgrade = record
        .as_object_mut()
        .and_then(|fields| fields.remove("upgrade"));
    let mut turn: InterruptedTurn = serde_json::from_value(record)?;
    if let Some(upgrade) = upgrade {
        match serde_json::from_value(upgrade) {
            Ok(upgrade) => turn.upgrade = upgrade,
            Err(_) => {
                tracing::warn!("Codex could not restore an optional interrupted turn review.")
            }
        }
    }
    Ok(turn)
}

pub(super) fn decode(mut loaded: BTreeSet<String>) -> io::Result<RecoverySnapshot> {
    let mut snapshot = RecoverySnapshot::default();
    let mut entries = loaded
        .iter()
        .filter(|entry| entry.starts_with(INTERRUPTION_NAMESPACE));
    if let Some(entry) = entries.next() {
        if entries.next().is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Duplicate daemon recovery records",
            ));
        }
        let metadata = entry.strip_prefix(INTERRUPTION_PREFIX).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Unsupported daemon recovery record version",
            )
        })?;
        let saved: ReadRecoveryV1 = serde_json::from_str(metadata).map_err(invalid_record)?;
        for (id, record) in saved.interrupted {
            snapshot
                .interrupted
                .insert(id, decode_turn(record).map_err(invalid_record)?);
        }
        snapshot.reviews = decode_reviews(saved.reviews);
        loaded.retain(|entry| !entry.starts_with(INTERRUPTION_NAMESPACE));
    }
    snapshot.interrupted.retain(|id, _| loaded.contains(id));
    snapshot.reviews.retain(|id, _| loaded.contains(id));
    snapshot.loaded = loaded;
    Ok(snapshot)
}

fn invalid_record(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

pub(super) fn encode(snapshot: &RecoverySnapshot) -> serde_json::Result<BTreeSet<String>> {
    let mut saved = snapshot.loaded.clone();
    if !snapshot.interrupted.is_empty() || !snapshot.reviews.is_empty() {
        saved.insert(format!(
            "{INTERRUPTION_PREFIX}{}",
            serde_json::to_string(&SavedRecoveryV1 {
                loaded: &snapshot.loaded,
                interrupted: &snapshot.interrupted,
                reviews: &snapshot.reviews,
            })?
        ));
    }
    Ok(saved)
}
