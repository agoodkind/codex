use super::*;

pub fn model_for_id(id: &str) -> ModelInfo {
    BUNDLED_MODELS
        .iter()
        .find(|model| model.slug == id)
        .cloned()
        .unwrap_or_else(|| model_info::text_model_from_slug(id))
}

pub fn models_from_ids(ids: impl IntoIterator<Item = String>) -> ModelsResponse {
    codex_provider_catalog::models_from_ids(ids, model_for_id)
}
