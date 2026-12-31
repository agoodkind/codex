//! Restore provider-specific request filtering from conversation history.

use codex_history::InitialHistory;
use codex_history::ResponseItemEnvelope;
use codex_history::RolloutItem;
use codex_protocol::ResponseItemId;
use codex_protocol::ThreadId;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::EventMsg;
use std::collections::HashSet;

pub fn provider_history_changed(items: &[RolloutItem], provider: &str) -> bool {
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

pub enum Replay {
    Unfiltered,
    Fresh,
    Resumed {
        owner: ThreadId,
        check_parent: Option<ThreadId>,
    },
}

impl Replay {
    pub fn plan(history: &InitialHistory, provider: &str, changed: bool) -> Self {
        if changed {
            return Self::Fresh;
        }
        let items = history.get_rollout_items();
        let crossed = provider_history_changed(items, provider);
        let marker = items.iter().any(|item| {
            replies(item)
                .iter()
                .any(|entry| replay_metadata(entry).is_some())
        });
        let InitialHistory::Resumed(resumed) = history else {
            return if crossed || marker {
                Self::Fresh
            } else {
                Self::Unfiltered
            };
        };
        let owner = resumed.conversation_id;
        if crossed || marker {
            return Self::Resumed {
                owner,
                check_parent: None,
            };
        }
        // The child's latest settings can match even when its parent started on another provider.
        let parent = items.first().and_then(|item| match item {
            RolloutItem::SessionMeta(meta) if meta.meta.id == owner => meta
                .meta
                .history_base
                .map(|base| meta.meta.forked_from_id.unwrap_or(base.thread_id)),
            _ => None,
        });
        match parent.filter(|id| *id != owner) {
            Some(id) => Self::Resumed {
                owner,
                check_parent: Some(id),
            },
            None => Self::Unfiltered,
        }
    }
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

pub fn eligible_outputs(
    items: &[RolloutItem],
    provider: &str,
    owner: ThreadId,
    is_model_generated_item: fn(&ResponseItem) -> bool,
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
