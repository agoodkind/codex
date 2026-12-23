//! [ag] Decodes catalogs from custom providers and prepares credentials from the launch environment.

use super::OpenAiModelsEndpoint;
use codex_api::ModelsClient;
use codex_http_client::HttpTransport;
use codex_login::CodexAuth;
use codex_model_provider_info::GatewayOAuthConfig;
use codex_models_manager::manager::ModelsEndpointClient;
use codex_models_manager::manager::models_from_ids;
use codex_protocol::error::CodexErr;
use codex_protocol::error::Result as CoreResult;
use codex_protocol::openai_models::ModelInfo;
use codex_protocol::openai_models::ModelsResponse;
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

pub(super) fn invalid_slug(slug: &str) -> bool {
    slug.trim().is_empty() || slug.chars().any(char::is_control)
}

// Custom providers may omit Codex-specific metadata. Normalize only their
// catalog responses, before the shared protocol decoder checks the remaining fields.
pub(super) fn decode_provider_models(
    body: &[u8],
    allow_public_list: bool,
) -> Result<Vec<ModelInfo>, codex_api::ApiError> {
    #[derive(serde::Deserialize)]
    struct Entry {
        id: String,
    }
    #[derive(serde::Deserialize)]
    struct PublicList {
        data: Vec<Entry>,
    }

    let invalid_catalog = || codex_api::ApiError::InvalidRequest {
        message:
            "Invalid model catalog. Check the provider’s model list or configure models explicitly."
                .into(),
    };
    let mut catalog: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| invalid_catalog())?;
    if allow_public_list && catalog.get("models").is_none() {
        let PublicList { data } = serde_json::from_value(catalog).map_err(|_| invalid_catalog())?;
        let ids = data
            .into_iter()
            .map(|entry| entry.id)
            .filter(|id| supports_text_responses(id));
        return Ok(models_from_ids(ids).models);
    }

    let models = catalog
        .get_mut("models")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(invalid_catalog)?;
    for (index, model) in models.iter_mut().enumerate() {
        let fields = model.as_object_mut().ok_or_else(invalid_catalog)?;
        fields.entry("priority").or_insert_with(|| index.into());
        fields.entry("support_verbosity").or_insert(false.into());
        fields
            .entry("experimental_supported_tools")
            .or_insert_with(|| serde_json::Value::Array(Vec::new()));
        // The decoder prefers an explicit model_messages template over legacy instructions.
        fields
            .entry("base_instructions")
            .or_insert_with(|| "".into());
    }
    let ModelsResponse { models } =
        serde_json::from_value(catalog).map_err(|_| invalid_catalog())?;
    Ok(models)
}

fn supports_text_responses(id: &str) -> bool {
    let name = id.rsplit('/').next().unwrap_or(id).to_ascii_lowercase();
    ![
        "text-embedding-",
        "dall-e-",
        "gpt-image-",
        "chatgpt-image-",
        "whisper-",
        "tts-",
        "sora-",
        "omni-moderation",
        "text-moderation",
        "gpt-audio",
        "gpt-realtime",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        && ![
            "-transcribe",
            "-tts",
            "-realtime",
            "-audio",
            "-image-only",
            "-embedding-",
        ]
        .iter()
        .any(|part| name.contains(part))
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
            manager.resolve_access_token().await?;
        }
        Ok(())
    }
}
