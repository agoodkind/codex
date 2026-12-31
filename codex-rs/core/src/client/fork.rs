//! [ag] Apply the active provider's request settings and history filter.

use super::*;
use codex_analytics::CompactionImplementation;
use codex_provider_history::LocalOutputs;
use codex_provider_history::RequestFilter;
use codex_provider_request::ReasoningLevels;
use std::collections::HashSet;

impl ModelClient {
    pub(super) fn filter_inherited_items(
        &self,
        input: &mut Vec<ResponseItem>,
        model_info: &ModelInfo,
        metadata: &CodexResponsesMetadata,
    ) -> Result<()> {
        let Some(outputs) = self.state.local_outputs.get() else {
            return Ok(());
        };
        let compaction_v2 = matches!(
            metadata.request_kind,
            Some(CodexResponsesRequestKind::Compaction(compaction))
                if matches!(compaction.implementation(), CompactionImplementation::ResponsesCompactionV2)
        );
        RequestFilter {
            lite: model_info.use_responses_lite,
            compaction_v2,
            instruction_kinds: [
                BaseInstructionsFragment::KIND,
                crate::context::world_state::IncrementalToolsUpdate::KIND,
            ],
        }
        .apply(input, outputs)
    }

    pub(super) fn request_effort(
        &self,
        model: &ModelInfo,
        selected: Option<ReasoningEffortConfig>,
    ) -> Option<ReasoningEffortConfig> {
        ReasoningLevels::from(model)
            .for_request(selected, self.state.provider.info().env_key.is_some())
    }

    pub(super) fn reasoning_fields(
        &self,
        reasoning: Reasoning,
    ) -> (Option<Reasoning>, Vec<String>) {
        let present = reasoning.effort.is_some()
            || reasoning.summary.is_some()
            || reasoning.context.is_some();
        let mut include = Vec::new();
        if codex_provider_request::include_encrypted_reasoning(
            self.state.provider.info().env_key.is_some(),
            present,
            reasoning.effort.as_ref(),
        ) {
            include.push("reasoning.encrypted_content".to_string());
        }
        (present.then_some(reasoning), include)
    }

    /// Standard Responses servers reject private Codex fields.
    pub(super) fn filter_client_metadata(
        &self,
        metadata: &mut Option<HashMap<String, String>>,
        include_internal: bool,
    ) {
        if !codex_provider_request::include_client_metadata(
            self.state.provider.info().env_key.is_some(),
            include_internal,
        ) {
            *metadata = None;
        }
    }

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
                .get_or_init(|| Arc::new(LocalOutputs::from(ids)));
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
        outputs.record_replay(self.state.thread_id, provider, items);
    }

    pub(crate) fn crossed_provider_boundary(&self) -> bool {
        self.state.local_outputs.get().is_some()
    }

    /// A newly selected provider cannot compact using the previous provider's model.
    pub(crate) fn pending_provider_change(&self) -> bool {
        self.state
            .local_outputs
            .get()
            .is_some_and(|outputs| outputs.pending_provider_change())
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
