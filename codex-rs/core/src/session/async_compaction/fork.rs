//! [ag] A turn can reuse background work only with the original provider and retention target.

use super::Session;
use super::TurnContext;
use crate::compact_keep::KeepPercent;
use codex_compaction_policy::BackgroundSettings;

#[derive(PartialEq, Eq)]
pub(super) struct TurnSettings(BackgroundSettings);

impl TurnSettings {
    pub(super) fn capture(turn: &TurnContext) -> Self {
        Self(BackgroundSettings {
            keep_percent: KeepPercent::for_turn(turn).0,
            provider_id: turn.config.model_provider_id.clone(),
        })
    }

    pub(super) fn matches(&self, turn: &TurnContext) -> bool {
        self.0.matches(&turn.config.model_provider_id, || {
            KeepPercent::for_turn(turn).0
        })
    }
}

// [ag] A background compaction can still stream while the foreground model waits.
pub(in crate::session) async fn running(sess: &Session) -> bool {
    !sess.state.lock().await.async_compaction.tasks.is_empty()
}
