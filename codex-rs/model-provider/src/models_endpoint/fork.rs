//! [ag] Fetch custom catalogs and prepare credentials from the launch environment.

use super::OpenAiModelsEndpoint;
use codex_api::ModelsClient;
use codex_http_client::HttpTransport;
use codex_login::CodexAuth;
use codex_model_provider_info::GatewayOAuthConfig;
use codex_models_manager::manager::ModelsEndpointClient;
use codex_models_manager::manager::model_for_id;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CoreResult;
use codex_protocol::openai_models::ModelInfo;
pub(super) use codex_provider_catalog::invalid_slug;
use http::HeaderMap;

/// Decode a custom provider's catalog, or use OpenAI's decoder for other catalogs.
pub(super) struct CatalogClient<T: HttpTransport> {
    pub(super) client: ModelsClient<T>,
    pub(super) provider_catalog: bool,
    pub(super) public_catalog: bool,
}

impl<T: HttpTransport> CatalogClient<T> {
    pub(super) async fn list_models(
        &self,
        url: String,
        headers: HeaderMap,
        limit: Option<usize>,
    ) -> Result<(Vec<ModelInfo>, Option<String>), codex_api::ApiError> {
        if !self.provider_catalog {
            return self.client.list_models(url, headers, limit).await;
        }
        let (body, etag) = self.client.list_models_raw(url, headers, limit).await?;
        Ok((decode_provider_models(&body, self.public_catalog)?, etag))
    }
}

pub(super) fn decode_provider_models(
    body: &[u8],
    allow_public_list: bool,
) -> Result<Vec<ModelInfo>, codex_api::ApiError> {
    codex_provider_catalog::decode_provider_models(body, allow_public_list, model_for_id)
        .map_err(|_| codex_api::ApiError::InvalidRequest {
            message:
                "Invalid model catalog. Check the provider’s model list or configure models explicitly."
                    .into(),
        })
}

impl OpenAiModelsEndpoint {
    pub(super) fn exports_gateway_token(&self) -> bool {
        self.provider_info
            .gateway_oauth
            .as_ref()
            .is_some_and(GatewayOAuthConfig::uses_credential_export)
            && codex_protocol::launch_environment::snapshot().is_some()
    }

    pub(super) fn catalog_identity(&self, auth: Option<&CodexAuth>) -> CoreResult<String> {
        let identity = crate::models_identity::identity(&self.provider_info, auth)?;
        if !self.exports_gateway_token() {
            return Ok(identity);
        }
        let token = self
            .gateway_auth_manager
            .as_ref()
            .and_then(|manager| manager.as_ref().ok())
            .and_then(|manager| manager.cached_export())
            .ok_or_else(|| {
                CodexErr::InvalidRequest("Gateway credentials are unavailable.".into())
            })?;
        use sha2::Digest;
        let digest = sha2::Sha256::new()
            .chain_update(identity)
            .chain_update(token.as_bytes())
            .finalize();
        Ok(format!("{digest:x}"))
    }

    pub(super) async fn prepare_launch_credentials(&self) -> CoreResult<()> {
        if codex_protocol::launch_environment::snapshot().is_some()
            && self.has_command_auth()
            && self.supports_gateway_catalog()
        {
            self.auth().await.ok_or_else(|| {
                CodexErr::InvalidRequest(
                    "The provider authentication command did not return a credential.".into(),
                )
            })?;
        }
        if self.exports_gateway_token()
            && let Some(Ok(manager)) = &self.gateway_auth_manager
        {
            manager.ensure_authenticated().await?;
        }
        Ok(())
    }
}
