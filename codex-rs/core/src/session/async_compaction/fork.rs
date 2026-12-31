//! [ag] A turn can reuse background work only with the original provider and retention target.

use super::Session;
use super::TurnContext;
use crate::compact_keep::KeepPercent;

#[derive(PartialEq, Eq)]
pub(super) struct TurnSettings {
    keep: KeepPercent,
    provider_id: String,
}

impl TurnSettings {
    pub(super) fn capture(turn: &TurnContext) -> Self {
        Self {
            keep: KeepPercent::for_turn(turn),
            provider_id: turn.config.model_provider_id.clone(),
        }
    }

    pub(super) fn matches(&self, turn: &TurnContext) -> bool {
        self.provider_id == turn.config.model_provider_id
            && self.keep == KeepPercent::for_turn(turn)
    }
}

// [ag] A background compaction can still stream while the foreground model waits.
pub(in crate::session) async fn running(sess: &Session) -> bool {
    !sess.state.lock().await.async_compaction.tasks.is_empty()
}
