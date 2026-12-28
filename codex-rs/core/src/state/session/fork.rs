//! [ag] Render context with the next window ID before accepting a retained suffix.

use super::AutoCompactWindowIds;
use super::SessionState;

impl SessionState {
    pub(crate) fn prepare_compaction_window(
        &self,
    ) -> (AutoCompactWindowIds, impl FnOnce(&mut Self) -> u64 + use<>) {
        let mut window = self.auto_compact_window.clone();
        let (number, ids) = window.advance(self.history.context_ids().next_window());
        (ids, move |state| {
            state.auto_compact_window = window;
            number
        })
    }
}
