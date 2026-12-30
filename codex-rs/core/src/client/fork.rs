//! [ag] Fork additions to `client`.

use super::*;

/// [ag] Strip provider-owned artifacts from request copies, preserving call IDs and tool results.
pub(crate) fn filter_inherited_items(
    input: &mut Vec<ResponseItem>,
    local: &HashSet<ResponseItemId>,
    lite: bool,
    request_kind: Option<CodexResponsesRequestKind>,
) -> Result<()> {
    use codex_analytics::CompactionImplementation;
    use codex_protocol::models::FunctionCallOutputContentItem;
    use codex_protocol::models::plaintext_agent_message_content;

    // The current request adds a final trigger without an ID. Only filter the history before it.
    let trigger = match request_kind {
        Some(CodexResponsesRequestKind::Compaction(metadata))
            if matches!(
                metadata.implementation(),
                CompactionImplementation::ResponsesCompactionV2
            ) =>
        {
            let Some(trigger @ ResponseItem::CompactionTrigger {}) = input.pop() else {
                return Err(CodexErr::InvalidRequest(
                    "Remote compaction v2 requires a final compaction trigger.".into(),
                ));
            };
            Some(trigger)
        }
        _ => None,
    };
    input.retain_mut(|item| {
        if item.id().is_some_and(|id| local.contains(id)) {
            return true;
        }
        if !lite
            && matches!(item, ResponseItem::Message { role, .. } if role == "developer")
            && let Some(mut content) = codex_context_fragments::to_annotated_content(item)
        {
            content.retain(|part| {
                !matches!(
                    part.kind().as_str(),
                    BaseInstructionsFragment::KIND
                        | crate::context::world_state::IncrementalToolsUpdate::KIND
                        | "model_switch.instructions"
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
            ResponseItem::AdditionalTools { .. } | ResponseItem::ConfigurationUpdate { .. } => lite,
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

impl ModelClient {
    pub(crate) fn with_provider_limit_id(mut self, id: &str) -> Self {
        if !codex_model_provider::provider_uses_first_party_auth_path(self.state.provider.info()) {
            self.provider_limit_id = Some(id.to_owned());
        }
        self
    }

    pub(crate) fn with_provider_history_boundary(self, changed: bool) -> Self {
        if changed {
            self.state.local_outputs.get_or_init(Default::default);
        }
        self
    }

    pub(crate) fn with_provider_outputs(self, outputs: Option<HashSet<ResponseItemId>>) -> Self {
        if let Some(ids) = outputs {
            self.state
                .local_outputs
                .get_or_init(|| Arc::new(StdMutex::new(ids)));
        }
        self
    }

    /// Save the active filter's decision on the host envelope, outside the model input.
    pub(crate) fn record_provider_replay(
        &self,
        provider: &str,
        items: &mut [codex_history::ResponseItemEnvelope],
    ) {
        let Some(outputs) = self.state.local_outputs.get() else {
            return;
        };
        let outputs = outputs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for entry in items {
            let local_output = entry.item.id().is_some_and(|id| outputs.contains(id));
            entry.metadata.get_or_insert_default().provider_replay =
                Some(Box::new(codex_history::ProviderReplay {
                    thread_id: self.state.thread_id,
                    provider: provider.to_owned(),
                    local_output,
                }));
        }
    }

    pub(crate) fn crossed_provider_boundary(&self) -> bool {
        self.state.local_outputs.get().is_some()
    }

    /// A newly selected provider cannot compact using the previous provider's model.
    pub(crate) fn pending_provider_change(&self) -> bool {
        self.state.local_outputs.get().is_some_and(|outputs| {
            outputs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
        })
    }

    /// [ag] Start a fresh connection without inheriting provider credentials or routing headers.
    pub(crate) fn for_provider(
        &self,
        provider: SharedModelProvider,
        config: &crate::config::Config,
        isolation: codex_extension_api::SessionIsolation,
        catalog: &crate::SharedModelsManager,
    ) -> Self {
        let state = &self.state;
        let mut next = Self::new(
            provider,
            self.agent_identity_policy,
            state.thread_id,
            state.context_ids.clone(),
            state.session_source.clone(),
            state.originator.clone(),
            state.model_verbosity,
            state.content_item_kinds_enabled,
            state.reasoning_effort_override_enabled,
            state.enable_request_compression,
            state.include_timing_metrics,
            state.beta_features_header.clone(),
            state.concurrent_reasoning_summaries_enabled,
            state.output_token_replay_enabled,
            state.attestation_provider.clone(),
            self.http_client_factory.clone(),
            config.workspace_routing_context(),
            self.request_contributors.clone(),
        )
        .with_provider_limit_id(&config.model_provider_id)
        .with_provider_history_boundary(true);
        next.quote_guardian_replies = self.quote_guardian_replies;
        next.prompt_cache_key_policy = self.prompt_cache_key_policy.clone();
        next.session_id_override = self.session_id_override.clone();
        next.event_sender = self.event_sender.clone();
        next.budget_policy = self.budget_policy.clone();
        next.executed_tool_calls = self.executed_tool_calls.clone();
        next.usage_attribution_policy = self.usage_attribution_policy;
        next.required_cyber_access_programs = self.required_cyber_access_programs.clone();
        next.cyber_policy = cyber_access_program::SessionPolicy::for_session(
            config,
            &state.session_source,
            isolation,
            catalog,
        );
        next.restored_history = true;
        next
    }
}

impl ModelClientSession {
    pub(crate) fn belongs_to(&self, client: &ModelClient) -> bool {
        Arc::ptr_eq(&self.client.state, &client.state)
    }
}
