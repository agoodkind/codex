//! [ag] Filter history when a conversation changes model providers.

use codex_history::ProviderReplay;
use codex_history::ResponseItemEnvelope;
use codex_protocol::ResponseItemId;
use codex_protocol::ThreadId;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result;
use codex_protocol::models::FunctionCallOutputContentItem;
use codex_protocol::models::ResponseItem;
use codex_protocol::models::plaintext_agent_message_content;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::MutexGuard;

mod replay;
pub use replay::Replay;
pub use replay::eligible_outputs;
pub use replay::provider_history_changed;

#[cfg(test)]
mod tests;

/// Keep the active provider's output IDs across requests within one client.
#[derive(Default, Debug)]
pub struct LocalOutputs(Mutex<HashSet<ResponseItemId>>);

impl From<HashSet<ResponseItemId>> for LocalOutputs {
    fn from(ids: HashSet<ResponseItemId>) -> Self {
        Self(Mutex::new(ids))
    }
}

impl LocalOutputs {
    fn ids(&self) -> MutexGuard<'_, HashSet<ResponseItemId>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn pending_provider_change(&self) -> bool {
        self.ids().is_empty()
    }

    pub fn remember(&self, id: &ResponseItemId) {
        self.ids().insert(id.clone());
    }

    /// Save eligibility on the host envelope, outside the model input.
    pub fn record_replay(
        &self,
        thread_id: ThreadId,
        provider: &str,
        items: &mut [ResponseItemEnvelope],
    ) {
        let outputs = self.ids();
        for entry in items {
            let local_output = entry.item.id().is_some_and(|id| outputs.contains(id));
            entry.metadata.get_or_insert_default().provider_replay =
                Some(Box::new(ProviderReplay {
                    thread_id,
                    provider: provider.to_owned(),
                    local_output,
                }));
        }
    }
}

pub struct RequestFilter {
    pub lite: bool,
    pub compaction_v2: bool,
    pub instruction_kinds: [&'static str; 2],
}

impl RequestFilter {
    pub fn apply(&self, input: &mut Vec<ResponseItem>, outputs: &LocalOutputs) -> Result<()> {
        let local = outputs.ids();
        // The request adds a final trigger without an ID. Only filter the history before it.
        let trigger = if self.compaction_v2 {
            let Some(trigger @ ResponseItem::CompactionTrigger {}) = input.pop() else {
                return Err(CodexErr::InvalidRequest(
                    "Remote compaction v2 requires a final compaction trigger.".into(),
                ));
            };
            Some(trigger)
        } else {
            None
        };
        input.retain_mut(|item| {
            if item.id().is_some_and(|id| local.contains(id)) {
                return true;
            }
            if !self.lite
                && matches!(item, ResponseItem::Message { role, .. } if role == "developer")
                && let Some(mut content) = codex_context_fragments::to_annotated_content(item)
            {
                content.retain(|part| {
                    !self.instruction_kinds.contains(&part.kind().as_str())
                        && !matches!(
                            part.kind().as_str(),
                            "model_switch.instructions"
                                | "model.instructions"
                                | "tools.deferred_namespaces"
                        )
                });
                if content.is_empty()
                    || codex_context_fragments::set_annotated_content(item, content).is_none()
                {
                    return false;
                }
            }
            item.set_id(None);
            item.clear_tool_result_ids();
            item.clear_tool_result_metadata();
            item.clear_encrypted_content();
            item.clear_internal_chat_message_metadata_passthrough();
            match item {
                // [ag] Standard requests already supply the active tools and base instructions.
                ResponseItem::AdditionalTools { .. } | ResponseItem::ConfigurationUpdate { .. } => {
                    self.lite
                }
                ResponseItem::Reasoning { .. }
                | ResponseItem::Compaction { .. }
                | ResponseItem::ContextCompaction { .. }
                | ResponseItem::CompactionTrigger {}
                | ResponseItem::Other => false,
                ResponseItem::Message { content, .. } => !content.is_empty(),
                ResponseItem::AgentMessage { content, .. } => {
                    plaintext_agent_message_content(content).is_some()
                }
                ResponseItem::FunctionCall {
                    encrypted_function_args,
                    ..
                } => {
                    *encrypted_function_args = None;
                    true
                }
                ResponseItem::FunctionCallOutput { output, .. }
                | ResponseItem::CustomToolCallOutput { output, .. } => {
                    if let Some(parts) = output.content_items_mut() {
                        parts.retain(|entry| {
                            !matches!(
                                entry,
                                FunctionCallOutputContentItem::EncryptedContent { .. }
                            )
                        });
                        if parts.is_empty() {
                            *output = codex_protocol::models::FunctionCallOutputPayload::from_text(
                                "The previous provider encrypted this tool result.".into(),
                            );
                        }
                    }
                    true
                }
                ResponseItem::LocalShellCall { .. }
                | ResponseItem::ToolSearchCall { .. }
                | ResponseItem::ToolSearchOutput { .. }
                | ResponseItem::CustomToolCall { .. }
                | ResponseItem::WebSearchCall { .. }
                | ResponseItem::ImageGenerationCall { .. } => true,
            }
        });
        input.extend(trigger);
        Ok(())
    }
}
