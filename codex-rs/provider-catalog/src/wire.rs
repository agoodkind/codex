use super::*;

#[derive(Debug)]
pub struct InvalidCatalog;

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

#[cfg(test)]
mod tests;
