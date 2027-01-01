//! [ag] Decode provider catalogs and apply model settings before the model manager caches them.

use codex_model_provider_info::ModelProviderInfo;
use codex_protocol::openai_models::ModelInfo;
use codex_protocol::openai_models::ModelVisibility;
use codex_protocol::openai_models::ModelsResponse;
use codex_protocol::openai_models::ReasoningEffortPreset;

#[cfg(test)]
mod tests;

pub enum Source {
    Static(ModelsResponse),
    Discover { provider_catalog: bool },
}

/// A named API key uses its own provider catalog. Disabling discovery selects only configured IDs.
pub fn select(
    provider: &ModelProviderInfo,
    configured: Option<ModelsResponse>,
    resolve: impl Fn(&str) -> ModelInfo,
) -> Source {
    let named_key = provider.env_key.is_some();
    let mut catalog = if provider.discover_models == Some(false) {
        ModelsResponse { models: Vec::new() }
    } else if !named_key && let Some(catalog) = configured {
        catalog
    } else {
        return Source::Discover {
            provider_catalog: named_key || provider.model_catalog_url.is_some(),
        };
    };
    apply_model_settings(provider, &mut catalog.models, resolve);
    Source::Static(catalog)
}

// [ag] Public model lists and explicit IDs supply names without capability metadata.
mod settings; // [ag]
pub use settings::apply_model_settings;
pub use settings::invalid_slug;
pub use settings::models_from_ids;

// Exact provider settings override both remote and bundled capability metadata.
mod wire; // [ag]
pub use wire::InvalidCatalog;
pub use wire::decode_provider_models;

// Custom providers may omit Codex-specific metadata. Normalize only their
// catalog responses, before the shared protocol decoder checks the remaining fields.
