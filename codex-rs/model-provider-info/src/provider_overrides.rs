use super::*;

/// Merge configured providers into the built-in provider catalog.
///
/// Configured providers extend the built-in set. Built-in providers are not
/// generally overridable. OpenAI allows a catalog URL override, while the
/// cloud-hosted OpenAI providers allow a limited
/// set of endpoint, authentication, header, and cloud-specific overrides.
pub fn merge_configured_model_providers(
    mut model_providers: HashMap<String, ModelProviderInfo>,
    configured_model_providers: HashMap<String, ModelProviderInfo>,
) -> Result<HashMap<String, ModelProviderInfo>, String> {
    for (key, mut provider) in configured_model_providers {
        // [ag] Keep the built-in connection settings for attribution-only entries.
        if let Some(built_in) = model_providers.get_mut(&key)
            && let Some(author) = provider.git_co_author.take()
        {
            built_in.git_co_author = Some(author);
            if provider == ModelProviderInfo::default() {
                continue;
            }
        }
        if key == "openai" {
            // Keep the built-in identity, inference routing, and authentication.
            if let Some(catalog_url) = provider.model_catalog_url.take()
                && let Some(built_in_provider) = model_providers.get_mut(&key)
            {
                let allowed = catalog_url.parse::<http::Uri>().ok().is_some_and(|uri| {
                    uri.scheme_str() == Some("https")
                        && uri.host().is_some_and(|host| {
                            codex_http_client::is_allowed_chatgpt_host(&host.to_ascii_lowercase())
                        })
                        && uri
                            .authority()
                            .is_some_and(|authority| !authority.as_str().contains('@'))
                });
                if !allowed {
                    return Err("model_providers.openai.model_catalog_url must use an allowed ChatGPT host. If you need to use a 3rd party host, configure a custom model_provider".to_string());
                }
                built_in_provider.model_catalog_url = Some(catalog_url);
            }
        } else if matches!(
            key.as_str(),
            AMAZON_BEDROCK_PROVIDER_ID | AMAZON_BEDROCK_RUNTIME_PROVIDER_ID
        ) {
            provider
                .validate_bedrock_override()
                .map_err(|message| format!("model_providers.{key} {message}"))?;
            let base_url_override = provider.base_url.take();
            let auth_override = provider.auth.take();
            let aws_override = provider.aws.take();
            let http_headers_override = provider.http_headers.take();
            if let Some(built_in_provider) = model_providers.get_mut(&key) {
                built_in_provider.base_url = base_url_override;
                built_in_provider.auth = auth_override;
                if let Some(aws_override) = aws_override {
                    built_in_provider.aws = Some(aws_override);
                }
                if let Some(http_headers_override) = http_headers_override {
                    built_in_provider
                        .http_headers
                        .get_or_insert_default()
                        .extend(http_headers_override);
                }
            }
        } else if key == GCP_PROVIDER_ID {
            merge_gcp_provider_overrides(model_providers.get_mut(&key), provider)?;
        } else {
            model_providers.entry(key).or_insert(provider);
        }
    }

    Ok(model_providers)
}

/// Validates GCP overrides and applies them when the built-in provider is present.
pub fn merge_gcp_provider_overrides(
    built_in: Option<&mut ModelProviderInfo>,
    mut overrides: ModelProviderInfo,
) -> Result<(), String> {
    overrides
        .validate_gcp_credential_file()
        .and_then(|()| overrides.validate())
        .map_err(|message| format!("model_providers.{GCP_PROVIDER_ID} {message}"))?;
    let base_url = overrides.base_url.take();
    let git_co_author = overrides.git_co_author.take(); // [ag]
    let auth = overrides.auth.take();
    let credential_file = overrides.credential_file.take();
    let http_headers = overrides.http_headers.take();
    let project_id = overrides.project_id.take();
    let location = overrides.location.take();
    if overrides != ModelProviderInfo::default() {
        return Err(format!(
            "model_providers.{GCP_PROVIDER_ID} only supports changing \
`base_url`, `auth`, `http_headers`, `project_id`, `location`, and `credential_file`; other non-default provider fields are not supported"
        ));
    }

    if let Some(provider) = built_in {
        if git_co_author.is_some() {
            provider.git_co_author = git_co_author;
        }
        provider.project_id = project_id;
        provider.location = location;
        provider.credential_file = credential_file;
        if let Some(base_url) = base_url {
            provider.base_url = Some(base_url);
        }
        if let Some(auth) = auth {
            provider.auth = Some(auth);
        }
        if let Some(http_headers) = http_headers {
            provider
                .http_headers
                .get_or_insert_default()
                .extend(http_headers);
        }
    }
    Ok(())
}
