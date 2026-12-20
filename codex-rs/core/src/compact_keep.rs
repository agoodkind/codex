//! [ag] Keep a contiguous suffix of the active conversation outside the summarization request.

use crate::context_manager::ContextManager;
use crate::context_manager::complete_exchange_boundary;
use crate::context_manager::estimate_item_token_count_with_audio;
use crate::context_manager::is_user_turn_boundary;
use crate::session::CompactionPrefix;
use crate::session::session::Session;
use crate::session::turn_context::TurnContext;
use codex_history::ResponseItemEnvelope;
use codex_login::AuthOwner;
use codex_protocol::config_types::AutoCompactTokenLimitScope;
use codex_protocol::models::ResponseItem;
use codex_protocol::protocol::EventMsg;
use codex_protocol::protocol::WarningEvent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeepPercent(pub(crate) u8);

impl KeepPercent {
    pub(crate) fn for_turn(turn: &TurnContext) -> Self {
        turn.extension_data
            .get::<Self>()
            .as_deref()
            .copied()
            .unwrap_or(Self(turn.config.compact_keep_percent))
    }

    pub(crate) fn split(
        self,
        history: &mut ContextManager,
        auth_owner: Option<AuthOwner>,
    ) -> Option<CompactionPrefix> {
        if self.0 == 0 {
            return None;
        }
        let len = self.cut(history)?;
        let prefix = CompactionPrefix {
            generation: history.history_version(),
            len,
            auth_owner,
        };
        history.truncate_for_compaction(len);
        Some(prefix)
    }

    fn cut(self, history: &ContextManager) -> Option<usize> {
        let items = history.annotated_items();
        let costs = items
            .iter()
            .map(|entry| {
                let item = &entry.item;
                match item {
                    ResponseItem::Message { role, .. }
                        if role != "assistant" && !is_user_turn_boundary(item) =>
                    {
                        0
                    }
                    ResponseItem::AdditionalTools { .. }
                    | ResponseItem::Reasoning { .. }
                    | ResponseItem::Compaction { .. }
                    | ResponseItem::ContextCompaction { .. } => 0,
                    _ => i128::from(estimate_item_token_count_with_audio(
                        item,
                        &history.file_audio_durations,
                    )),
                }
            })
            .collect::<Vec<_>>();
        let mut remaining = costs.iter().sum::<i128>() * i128::from(self.0) / 100;
        let mut cut = items.len();
        for (index, cost) in costs.iter().enumerate().rev() {
            // Keep prior checkpoints in the summary input, including local user-role summaries.
            if is_checkpoint(&items[index].item) || *cost > remaining {
                break;
            }
            remaining -= cost;
            if *cost > 0 {
                cut = index;
            }
        }
        let cut = complete_exchange_boundary(items, cut);
        (cut < items.len() && costs[cut..].iter().any(|cost| *cost > 0)).then_some(cut)
    }
}

fn is_checkpoint(item: &ResponseItem) -> bool {
    match item {
        ResponseItem::Compaction { .. } | ResponseItem::ContextCompaction { .. } => true,
        ResponseItem::Message { role, content, .. } if role == "user" => content.iter().any(|part| {
            matches!(part, codex_protocol::models::ContentItem::InputText { text } if crate::compact::is_summary_message(text))
        }),
        _ => false,
    }
}

// Check the assembled history before advancing the window or publishing a checkpoint.
pub(crate) struct Retention {
    pub(crate) keep: KeepPercent,
    limit: Option<i64>,
    over_limit: bool,
    reduced: bool,
}

impl Retention {
    pub(crate) fn new(turn: &TurnContext) -> Self {
        let auto_limit = match turn.config.model_auto_compact_token_limit_scope {
            AutoCompactTokenLimitScope::Total => turn.model_info().auto_compact_token_limit(),
            AutoCompactTokenLimitScope::BodyAfterPrefix => None,
        };
        let limit = turn
            .model_context_window()
            .into_iter()
            .chain(auto_limit)
            .min();
        Self {
            keep: KeepPercent::for_turn(turn),
            limit,
            over_limit: false,
            reduced: false,
        }
    }

    pub(crate) fn fits(
        &mut self,
        history: &ContextManager,
        items: &[ResponseItemEnvelope],
        instructions: &str,
    ) -> bool {
        if self.keep.0 == 0 {
            return true;
        }
        self.over_limit = self
            .limit
            .is_some_and(|limit| history.estimate_items(items, instructions) >= limit);
        !self.over_limit
    }

    pub(crate) async fn reduce_if_needed(&mut self, sess: &Session, turn: &TurnContext) -> bool {
        if !self.over_limit {
            return false;
        }
        // Bound retries to one smaller suffix followed by ordinary compaction.
        self.keep.0 = if self.reduced { 0 } else { self.keep.0 / 2 };
        self.reduced = true;
        self.over_limit = false;
        let message = format!(
            "The summary and recent history exceed the context limit. Codex will retry compaction with a {}% retention target.",
            self.keep.0
        );
        sess.send_event(turn, EventMsg::Warning(WarningEvent { message }))
            .await;
        true
    }
}
