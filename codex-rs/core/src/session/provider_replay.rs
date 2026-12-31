//! [ag] Load the parent session only when the replay policy needs its initial provider.

use super::*;
use crate::context_manager::is_model_generated_item;
use codex_provider_history::Replay;

impl Session {
    #[cfg(test)]
    pub(super) fn provider_history_changed(items: &[RolloutItem], provider: &str) -> bool {
        codex_provider_history::provider_history_changed(items, provider)
    }

    pub(crate) async fn provider_replay_outputs(
        history: &InitialHistory,
        provider: &str,
        changed: bool,
        store: &dyn ThreadStore,
    ) -> Option<HashSet<ResponseItemId>> {
        match Replay::plan(history, provider, changed) {
            Replay::Unfiltered => None,
            Replay::Fresh => Some(HashSet::new()),
            Replay::Resumed {
                owner,
                check_parent,
            } => {
                if let Some(parent) = check_parent
                    && !parent_changed(store, parent, provider).await
                {
                    return None;
                }
                Some(codex_provider_history::eligible_outputs(
                    history.get_rollout_items(),
                    provider,
                    owner,
                    is_model_generated_item,
                ))
            }
        }
    }
}

async fn parent_changed(store: &dyn ThreadStore, parent: ThreadId, provider: &str) -> bool {
    let thread = store
        .read_thread(ReadThreadParams {
            thread_id: parent,
            include_archived: true,
            include_history: false,
        })
        .await;
    let Ok(thread) = thread else {
        warn!("could not verify the parent provider; filtering inherited history");
        return true;
    };
    if !store.as_any().is::<LocalThreadStore>() {
        return thread.model_provider != provider;
    }
    // Read the immutable header. The parent may have switched again since the fork.
    if let Some(path) = thread.rollout_path
        && let Ok(line) = codex_rollout::read_session_meta_line(&path).await
        && line.meta.id == parent
        && let Some(initial) = line.meta.model_provider
    {
        return initial != provider;
    }
    warn!("could not read the parent provider at creation; filtering inherited history");
    true
}
