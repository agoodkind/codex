use serde::Deserialize;
use serde::Deserializer;

pub(super) fn end() -> usize {
    // The editor clamps this value to the end after it restores the draft text.
    usize::MAX
}

pub(crate) fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<usize>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    let cursor = value.as_u64().and_then(|index| usize::try_from(index).ok());
    if !value.is_null() && cursor.is_none() {
        tracing::warn!("Codex could not restore the saved draft cursor position.");
    }
    Ok(cursor)
}

pub(super) fn read_or_end<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    read(deserializer).map(|cursor| cursor.unwrap_or_else(end))
}
