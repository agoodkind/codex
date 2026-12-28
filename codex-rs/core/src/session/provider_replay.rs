//! [ag] Restore provider-specific request filtering from the existing conversation history.

use super::*;
use crate::context_manager::is_model_generated_item;

impl Session {
    pub(super) fn provider_history_changed(items: &[RolloutItem], provider: &str) -> bool {
        items.iter().any(|item| match item {
            RolloutItem::SessionMeta(meta) => meta
                .meta
                .model_provider
                .as_deref()
                .is_some_and(|id| id != provider),
            _ => matches!(item.event_msg(), Some(EventMsg::ThreadSettingsApplied(event))
                if event.thread_settings.model_provider_id != provider),
        })
    }

    pub(crate) async fn provider_replay_outputs(
        history: &InitialHistory,
        provider: &str,
        changed: bool,
        store: &dyn ThreadStore,
    ) -> Option<HashSet<ResponseItemId>> {
        if changed {
            return Some(HashSet::new());
        }
        let items = history.get_rollout_items();
        let crossed = Self::provider_history_changed(items, provider);
        let marker = items.iter().any(|item| {
            replies(item)
                .iter()
                .any(|entry| replay_metadata(entry).is_some())
        });
        let InitialHistory::Resumed(resumed) = history else {
            return (crossed || marker).then(HashSet::new);
        };
        let thread_id = resumed.conversation_id;
        let parent = items.first().and_then(|item| match item {
            RolloutItem::SessionMeta(meta) if meta.meta.id == thread_id => meta
                .meta
                .history_base
                .map(|base| meta.meta.forked_from_id.unwrap_or(base.thread_id)),
            _ => None,
        });
        // A paginated child starts with its own session header. Its parent's original
        // provider can differ even when the most recent settings match the child.
        if !crossed && !marker {
            let parent = parent.filter(|id| *id != thread_id)?;
            if !parent_changed(store, parent, provider).await {
                return None;
            }
        }
        Some(eligible_outputs(items, provider, thread_id))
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

fn replay_metadata(entry: &ResponseItemEnvelope) -> Option<&codex_history::ProviderReplay> {
    entry.metadata.as_ref()?.provider_replay.as_deref()
}

fn replies(item: &RolloutItem) -> &[ResponseItemEnvelope] {
    match item {
        RolloutItem::ResponseItem(entry) => std::slice::from_ref(entry),
        RolloutItem::Compacted(checkpoint) => checkpoint
            .replacement_history
            .as_deref()
            .unwrap_or_default(),
        _ => &[],
    }
}

fn eligible_outputs(
    items: &[RolloutItem],
    provider: &str,
    owner: ThreadId,
) -> HashSet<ResponseItemId> {
    let mut outputs = HashSet::new();
    let mut selected = None;
    let mut local_turn = None;
    for item in items {
        match item.event_msg() {
            Some(EventMsg::ThreadSettingsApplied(event)) => {
                selected = Some(
                    event.thread_settings.model_provider_id == provider
                        && event.thread_id == Some(owner),
                );
                if selected == Some(false) {
                    outputs.clear();
                    local_turn = None;
                }
            }
            Some(EventMsg::TurnStarted(event)) => {
                local_turn = (selected == Some(true)).then_some(event.turn_id.as_str());
            }
            Some(EventMsg::TurnComplete(_) | EventMsg::TurnAborted(_)) => local_turn = None,
            _ => {}
        }
        let checkpoint = matches!(item, RolloutItem::Compacted(_));
        if checkpoint {
            outputs.clear();
        }
        for entry in replies(item) {
            // Older recordings lack eligibility. Only recover model output after
            // an explicit selection, never a client item or an unmarked checkpoint.
            let local = if let Some(saved) = replay_metadata(entry) {
                saved.thread_id == owner
                    && saved.provider == provider
                    && saved.local_output
                    && (checkpoint || selected != Some(false))
            } else {
                !checkpoint
                    && local_turn.is_some()
                    && entry.item.turn_id() == local_turn
                    && is_model_generated_item(&entry.item)
            };
            if local && let Some(id) = entry.item.id() {
                outputs.insert(id.clone());
            }
        }
    }
    outputs
}
