use super::*;

/// Whether this ID is reserved for a built-in provider, even when it allows some overrides.
pub fn is_reserved_model_provider_id(provider_id: &str) -> bool {
    RESERVED_MODEL_PROVIDER_IDS.contains(&provider_id)
}

pub fn validate_reserved_model_provider_ids(
    model_providers: &HashMap<String, ModelProviderInfo>,
) -> Result<(), String> {
    let mut conflicts = model_providers
        .keys()
        .filter(|key| {
            if model_providers[*key].only_overrides_git_co_author() {
                // [ag]
                return false;
            }
            if key.as_str() == "openai" {
                let provider = &model_providers[*key];
                return provider
                    != &ModelProviderInfo {
                        model_catalog_url: provider.model_catalog_url.clone(),
                        git_co_author: provider.git_co_author.clone(), // [ag]
                        ..Default::default()
                    };
            }
            !matches!(
                key.as_str(),
                AMAZON_BEDROCK_PROVIDER_ID | AMAZON_BEDROCK_RUNTIME_PROVIDER_ID | GCP_PROVIDER_ID
            ) && is_reserved_model_provider_id(key)
        })
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>();
    conflicts.sort_unstable();
    if conflicts.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "model_providers contains reserved built-in provider IDs: {}. \
Built-in providers cannot be overridden. Rename your custom provider (for example, `openai-custom`).",
            conflicts.join(", ")
        ))
    }
}

pub fn validate_model_providers(
    model_providers: &HashMap<String, ModelProviderInfo>,
) -> Result<(), String> {
    validate_reserved_model_provider_ids(model_providers)?;
    for (key, provider) in model_providers {
        if is_reserved_model_provider_id(key) && provider.only_overrides_git_co_author() {
            // [ag]
            continue;
        }
        if matches!(
            key.as_str(),
            AMAZON_BEDROCK_PROVIDER_ID | AMAZON_BEDROCK_RUNTIME_PROVIDER_ID
        ) {
            provider
                .validate_bedrock_override()
                .map_err(|message| format!("model_providers.{key} {message}"))?;
        } else if provider.aws.is_some() {
            return Err(format!(
                "model_providers.{key}: provider aws is only supported for \
`{AMAZON_BEDROCK_PROVIDER_ID}` or `{AMAZON_BEDROCK_RUNTIME_PROVIDER_ID}`"
            ));
        }
        if !matches!(
            key.as_str(),
            AMAZON_BEDROCK_PROVIDER_ID | AMAZON_BEDROCK_RUNTIME_PROVIDER_ID | GCP_PROVIDER_ID
        ) && key != "openai"
            && provider.name.trim().is_empty()
        {
            return Err(format!(
                "model_providers.{key}: provider name must not be empty"
            ));
        }
        if key == GCP_PROVIDER_ID {
            provider
                .validate_gcp_credential_file()
                .map_err(|message| format!("model_providers.{key}: {message}"))?;
        }
        provider
            .validate()
            .map_err(|message| format!("model_providers.{key}: {message}"))?;
    }
    Ok(())
}

pub fn validate_oss_provider(provider: &str) -> std::io::Result<()> {
    match provider {
        LMSTUDIO_OSS_PROVIDER_ID | OLLAMA_OSS_PROVIDER_ID => Ok(()),
        LEGACY_OLLAMA_CHAT_PROVIDER_ID => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            OLLAMA_CHAT_PROVIDER_REMOVED_ERROR,
        )),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Invalid OSS provider '{provider}'. Must be one of: {LMSTUDIO_OSS_PROVIDER_ID}, {OLLAMA_OSS_PROVIDER_ID}"
            ),
        )),
    }
}
