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
pub fn models_from_ids(
    ids: impl IntoIterator<Item = String>,
    resolve: impl Fn(&str) -> ModelInfo,
) -> ModelsResponse {
    let models = ids
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let mut model = resolve(&id);
            model.priority = i32::try_from(index).unwrap_or(i32::MAX);
            model.visibility = ModelVisibility::List;
            model.display_name.clone_from(&model.slug);
            // Public model IDs do not advertise the Codex configuration-update protocol.
            model.supports_reasoning_effort_updates = false;
            model.use_responses_lite = false;
            model.upgrade = None;
            model.availability_nux = None;
            model
        })
        .collect();
    ModelsResponse { models }
}

// Exact provider settings override both remote and bundled capability metadata.
pub fn apply_model_settings(
    provider: &ModelProviderInfo,
    models: &mut Vec<ModelInfo>,
    resolve: impl Fn(&str) -> ModelInfo,
) {
    let Some(configured) = &provider.models else {
        return;
    };
    let mut existing: std::collections::HashSet<_> =
        models.iter().map(|model| model.slug.as_str()).collect();
    let missing = configured
        .iter()
        .filter(|model| existing.insert(&model.id))
        .map(|model| model.id.clone());
    let mut additions = models_from_ids(missing, resolve).models;
    let offset = models
        .iter()
        .map(|model| model.priority)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    for model in &mut additions {
        model.priority = model.priority.saturating_add(offset);
    }
    models.extend(additions);
    for model in models {
        let Some(settings) = configured
            .iter()
            .find(|entry| entry.id == model.slug)
            .and_then(|entry| entry.reasoning.as_ref())
        else {
            continue;
        };
        model.supported_reasoning_levels = settings
            .reasoning_efforts
            .iter()
            .map(|effort| {
                model
                    .supported_reasoning_levels
                    .iter()
                    .find(|preset| &preset.effort == effort)
                    .cloned()
                    .unwrap_or_else(|| ReasoningEffortPreset {
                        effort: effort.clone(),
                        description: String::new(),
                    })
            })
            .collect();
        model
            .default_reasoning_level
            .clone_from(&settings.default_reasoning_effort);
        if let Some(summaries) = settings.supports_reasoning_summary {
            model.supports_reasoning_summary_parameter = summaries;
        }
    }
}

pub fn invalid_slug(slug: &str) -> bool {
    slug.trim().is_empty() || slug.chars().any(char::is_control)
}

#[derive(Debug)]
pub struct InvalidCatalog;

// Custom providers may omit Codex-specific metadata. Normalize only their
// catalog responses, before the shared protocol decoder checks the remaining fields.
pub fn decode_provider_models(
    body: &[u8],
    allow_public_list: bool,
    resolve: impl Fn(&str) -> ModelInfo,
) -> Result<Vec<ModelInfo>, InvalidCatalog> {
    #[derive(serde::Deserialize)]
    struct Entry {
        id: String,
    }
    #[derive(serde::Deserialize)]
    struct PublicList {
        data: Vec<Entry>,
    }

    let mut catalog: serde_json::Value =
        serde_json::from_slice(body).map_err(|_| InvalidCatalog)?;
    if allow_public_list && catalog.get("models").is_none() {
        let PublicList { data } = serde_json::from_value(catalog).map_err(|_| InvalidCatalog)?;
        let ids = data
            .into_iter()
            .map(|entry| entry.id)
            .filter(|id| supports_text_responses(id));
        return Ok(models_from_ids(ids, resolve).models);
    }

    let models = catalog
        .get_mut("models")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or(InvalidCatalog)?;
    for (index, model) in models.iter_mut().enumerate() {
        let fields = model.as_object_mut().ok_or(InvalidCatalog)?;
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
    let ModelsResponse { models } = serde_json::from_value(catalog).map_err(|_| InvalidCatalog)?;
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
