use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct PendingTurnStarts(HashMap<String, Arc<Value>>);

impl PendingTurnStarts {
    pub(super) fn remember(&mut self, id: String, value: Arc<Value>) {
        self.0.insert(id, value);
    }

    pub(super) fn record_for(&self, start: Option<&str>) -> Option<&Arc<Value>> {
        start.and_then(|id| self.0.get(id))
    }

    pub(super) fn complete(&mut self, start: Option<&str>) {
        if let Some(id) = start {
            self.0.remove(id);
        }
    }
}
