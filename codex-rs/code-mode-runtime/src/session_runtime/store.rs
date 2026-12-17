//! [ag] Transfer committed Code Mode values outside the JavaScript isolate.

use super::SessionRuntime;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    version: u8,
    next_cell_id: u64,
    // Store each JSON value separately to preserve the original JSON nesting limit.
    entries: Vec<(String, String)>,
}

impl SessionRuntime {
    pub(crate) async fn export_store(&self) -> Result<Vec<u8>, String> {
        let (stored, next_cell_id) = {
            let values = self.inner.stored_values.lock().await;
            (
                values.clone(),
                self.inner.next_cell_id.load(Ordering::Relaxed),
            )
        };
        let mut entries = Vec::with_capacity(stored.len());
        for (key, value) in stored {
            let json = serde_json::to_string(value.as_ref())
                .map_err(|_| "Cannot encode a stored value")?;
            entries.push((key, json));
        }
        serde_json::to_vec(&Checkpoint {
            version: 1,
            next_cell_id,
            entries,
        })
        .map_err(|_| "Cannot encode the Code Mode checkpoint".into())
    }

    pub(crate) async fn import_store(&self, bytes: &[u8]) -> Result<(), String> {
        let checkpoint: Checkpoint =
            serde_json::from_slice(bytes).map_err(|_| "Invalid Code Mode checkpoint")?;
        if checkpoint.version != 1 || checkpoint.next_cell_id == 0 {
            return Err("Unsupported Code Mode checkpoint".into());
        }
        let mut restored = HashMap::with_capacity(checkpoint.entries.len());
        for (key, json) in checkpoint.entries {
            let value =
                crate::runtime::parse_stored_json(&json).map_err(|_| "Invalid Code Mode value")?;
            if restored.insert(key, Arc::new(value)).is_some() {
                return Err("Duplicate Code Mode key".into());
            }
        }
        let mut values = self.inner.stored_values.lock().await;
        // A new execution reserves its cell ID before it reads this map.
        if !values.is_empty()
            || self
                .inner
                .next_cell_id
                .compare_exchange(
                    1,
                    checkpoint.next_cell_id,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                )
                .is_err()
        {
            return Err("Restore Code Mode values into an unused session".into());
        }
        *values = restored;
        Ok(())
    }
}
