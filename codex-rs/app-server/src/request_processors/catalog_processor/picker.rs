//! [ag] Prepare picker rows without waiting for a provider to answer.

use super::*;
use codex_app_server_protocol::ModelProviderListResponse;
use codex_protocol::openai_models::ModelPreset;
use std::collections::BTreeMap;

impl CatalogRequestProcessor {
    pub(super) fn picker_page(
        &self,
        params: ModelListParams,
        config: &Config,
        presets: Vec<ModelPreset>,
    ) -> Result<ModelListResponse, JSONRPCErrorError> {
        let provider = codex_model_provider::create_model_provider(
            config.model_provider.clone(),
            Some(self.thread_manager.auth_manager()),
        );
        Self::model_page(params, presets, provider.capabilities().reasoning_summaries)
    }

    pub(crate) async fn ready_provider_models(
        &self,
        providers: &ModelProviderListResponse,
    ) -> BTreeMap<String, ModelListResponse> {
        let ids = providers
            .data
            .iter()
            .filter(|entry| {
                entry.id != providers.default_provider_id && entry.eligible_for_picker()
            })
            .map(|entry| entry.id.as_str());
        let ready = self.model_catalog.ready_picker_models(ids).await;
        ready
            .into_iter()
            .filter_map(|(config, presets)| {
                let params = ModelListParams {
                    model_provider: Some(config.model_provider_id.clone()),
                    include_hidden: Some(true),
                    cursor: None,
                    limit: None,
                };
                let models = self.picker_page(params, &config, presets).ok()?;
                Some((config.model_provider_id.clone(), models))
            })
            .collect()
    }
}
