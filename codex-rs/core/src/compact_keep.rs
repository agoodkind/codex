//! [ag] Keep a contiguous suffix of the active conversation outside the summarization request.

use crate::context_manager::ContextManager;
use crate::context_manager::complete_exchange_boundary;
use crate::context_manager::estimate_item_token_count_with_audio;
use crate::context_manager::is_user_turn_boundary;
use crate::session::CompactionPrefix;
use crate::session::session::Session;
use crate::session::turn_context::TurnContext;
use codex_compaction_policy::Attempt;
use codex_compaction_policy::Retry;
use codex_history::ResponseItemEnvelope;
use codex_login::AuthOwner;
use codex_protocol::config_types::AutoCompactTokenLimitScope;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CodexResult;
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
        codex_compaction_policy::suffix_boundary(
            self.0,
            &costs,
            |index| is_checkpoint(&items[index].item),
            |cut| complete_exchange_boundary(items, cut),
        )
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
pub(crate) struct Retention(codex_compaction_policy::Retention);

impl Retention {
    pub(crate) fn new(turn: &TurnContext) -> Self {
        let auto_limit = match turn.config.model_auto_compact_token_limit_scope {
            AutoCompactTokenLimitScope::Total => turn.model_info().auto_compact_token_limit(),
            AutoCompactTokenLimitScope::BodyAfterPrefix => None,
        };
        Self(codex_compaction_policy::Retention::new(
            KeepPercent::for_turn(turn).0,
            turn.model_context_window(),
            auto_limit,
        ))
    }

    pub(crate) fn split(
        &self,
        history: &mut ContextManager,
        auth_owner: Option<AuthOwner>,
    ) -> Option<CompactionPrefix> {
        KeepPercent(self.0.keep_percent()).split(history, auth_owner)
    }

    pub(crate) fn fits(
        &mut self,
        history: &ContextManager,
        items: &[ResponseItemEnvelope],
        instructions: &str,
    ) -> bool {
        self.0.fits(|| history.estimate_items(items, instructions))
    }

    pub(crate) async fn retry_after_rejection(
        &mut self,
        attempt: Attempt,
        sess: &Session,
        turn: &TurnContext,
    ) -> CodexResult<()> {
        match self.0.after_rejection(attempt) {
            Retry::Foreground => Ok(()),
            Retry::ConversationChanged => Err(CodexErr::InvalidRequest(
                "Conversation changed during compaction. Retry /compact.".into(),
            )),
            Retry::Reduced(percent) => {
                let message = format!(
                    "The summary and recent history exceed the context limit. Codex will retry compaction with a {percent}% retention target."
                );
                sess.send_event(turn, EventMsg::Warning(WarningEvent { message }))
                    .await;
                Ok(())
            }
        }
    }
}
