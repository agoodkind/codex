//! [ag] Preserve the transcript of a temporary side chat until it closes.

use super::ForkPersistence;
use super::session::Session;
use crate::CodexThread;
use codex_context_fragments::SideConversationPolicy;
use codex_history::RolloutItem;
use codex_protocol::protocol::HistoryPosition;
use codex_protocol::protocol::ThreadHistoryMode;
use codex_thread_store::ForkBoundary;
use codex_thread_store::LocalThreadStore;
use codex_thread_store::PrepareForkParams;
use codex_thread_store::ThreadStore;
use codex_thread_store::ThreadStoreError;
use codex_thread_store::ThreadStoreResult;
use std::sync::Mutex;

/// The private daemon handoff includes the temporary transcript alongside the model checkpoint.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct TemporarySideChatHistory {
    parent_end: Option<HistoryPosition>,
    items: Mutex<Vec<RolloutItem>>,
}

impl TemporarySideChatHistory {
    pub(super) fn new(persistence: &ForkPersistence) -> Self {
        // A paginated fork records only local events. Read the frozen parent prefix on demand.
        let parent_end = match persistence {
            ForkPersistence::Referenced { history_base, .. } => *history_base,
            ForkPersistence::Copied | ForkPersistence::CopiedDeferred => None,
        };
        Self {
            parent_end,
            items: Mutex::default(),
        }
    }
}

impl Session {
    pub(super) fn record_temporary_side_chat(&self, items: &[RolloutItem]) {
        if self.live_thread().is_none()
            && let Some(history) = self
                .services
                .thread_extension_data
                .get::<TemporarySideChatHistory>()
        {
            let records =
                codex_rollout::persisted_rollout_items(items, ThreadHistoryMode::Paginated);
            if !records.is_empty() {
                history
                    .items
                    .lock()
                    .expect("temporary side chat history")
                    .extend(records);
            }
        }
    }
}

impl CodexThread {
    /// Copy the side chat at its current boundary without changing the source or its parent.
    pub async fn side_chat_fork_history(
        &self,
        store: &dyn ThreadStore,
    ) -> ThreadStoreResult<Vec<RolloutItem>> {
        let id = self.session.thread_id();
        let config = self.config_snapshot().await;
        let mut history = if config.ephemeral {
            let temporary = self
                .thread_extension_data()
                .get::<TemporarySideChatHistory>()
                .ok_or_else(|| ThreadStoreError::InvalidRequest {
                    message: "The temporary side chat transcript is unavailable.".into(),
                })?;
            let local = temporary
                .items
                .lock()
                .expect("temporary side chat history")
                .clone();
            if let (Some(parent), Some(end)) = (config.forked_from_thread_id, temporary.parent_end)
            {
                let mut prefix = copy_prefix(store, parent, end).await?;
                prefix.extend(local);
                prefix
            } else {
                local
            }
        } else {
            let fork = store
                .prepare_fork(PrepareForkParams {
                    thread_id: id,
                    boundary: ForkBoundary::Latest,
                })
                .await?;
            let end = fork
                .history_base
                .ok_or_else(|| ThreadStoreError::InvalidRequest {
                    message: "The saved side chat has no history to fork.".into(),
                })?;
            copy_prefix(store, id, end).await?
        };
        history.retain_mut(|item| match item {
            RolloutItem::SessionMeta(_) => false,
            RolloutItem::ResponseItem(response) => {
                SideConversationPolicy::retain_for_main_chat(&mut response.item)
            }
            RolloutItem::Compacted(checkpoint) => {
                if let Some(items) = &mut checkpoint.replacement_history {
                    items.retain_mut(|response| {
                        SideConversationPolicy::retain_for_main_chat(&mut response.item)
                    });
                }
                true
            }
            _ => true,
        });
        Ok(history)
    }
}

async fn copy_prefix(
    store: &dyn ThreadStore,
    source: codex_protocol::ThreadId,
    end: HistoryPosition,
) -> ThreadStoreResult<Vec<RolloutItem>> {
    let local =
        store
            .as_any()
            .downcast_ref::<LocalThreadStore>()
            .ok_or(ThreadStoreError::Unsupported {
                operation: "copy side chat history",
            })?;
    local.copy_fork_history(source, end).await
}
