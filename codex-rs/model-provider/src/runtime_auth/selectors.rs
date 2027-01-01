use super::*;

/// An unrecognized OpenAI origin must not silently fall back to legacy auth.
pub fn validate_runtime_destination(destination: Option<&str>) -> CodexResult<()> {
    if destination.is_some_and(|url| classify_openai_api_url(url) == OpenAiDestination::Unsupported)
    {
        return Err(CodexErr::UnsupportedOperation(
            "runtime auth does not support this OpenAI endpoint".to_string(),
        ));
    }
    Ok(())
}

/// Do not send a provider's credentials to registration in another OpenAI environment.
pub fn validate_runtime_environment(
    runtime: &RuntimeAuthManager,
    destination: Option<&str>,
) -> CodexResult<()> {
    let registration_url = runtime
        .registration_url()
        .map_err(|err| CodexErr::InvalidRequest(err.to_string()))?;
    let registration_is_staging = match registration_url
        .host_str()
        .map(|host| host.trim_end_matches('.'))
    {
        Some("auth.openai.com") => false,
        Some("auth.api.openai.org") => true,
        // Explicit registration targets also support local test servers.
        _ => return Ok(()),
    };
    let destination_is_staging = match destination {
        Some(destination) => {
            let destination = url::Url::parse(destination)
                .map_err(|_| CodexErr::InvalidRequest("invalid runtime auth destination".into()))?;
            let host = destination
                .host_str()
                .unwrap_or_default()
                .trim_end_matches('.');
            matches!(
                host,
                "api.openai.org" | "api.openai-staging.com" | "chatgpt-staging.com"
            ) || host.ends_with(".chatgpt-staging.com")
        }
        // Both implicit model-provider defaults use production.
        None => false,
    };
    if registration_is_staging != destination_is_staging {
        return Err(CodexErr::InvalidRequest(
            "Requests must use the same production or staging environment as runtime registration"
                .into(),
        ));
    }
    Ok(())
}

/// Select runtime auth for supported OpenAI URLs; reject unsupported OpenAI URLs.
pub fn runtime_auth_for_url<'a>(
    runtime: Option<&'a (Arc<RuntimeAuthManager>, RuntimeAuthMode)>,
    url: &str,
) -> CodexResult<Option<&'a (Arc<RuntimeAuthManager>, RuntimeAuthMode)>> {
    if runtime.is_some() {
        validate_runtime_destination(Some(url))?;
    }
    let runtime = runtime.filter(|_| classify_openai_api_url(url) == OpenAiDestination::Supported);
    if let Some((manager, _)) = runtime {
        validate_runtime_environment(manager, Some(url))?;
    }
    Ok(runtime)
}

/// Account and organization selectors must agree with the registered actor.
/// API project access is authorized by the backend for each request.
pub fn validate_runtime_selectors(headers: &HeaderMap, actor: &ActorInfo) -> CodexResult<()> {
    let validate = |name: &str, expected: Option<&str>| {
        if let Some(value) = headers.get(name)
            && value.to_str().ok() != expected
        {
            return Err(CodexErr::UnsupportedOperation(format!(
                "configured {name} does not match the registered runtime"
            )));
        }
        Ok(())
    };
    match actor {
        ActorInfo::Chatgpt { account_id, .. } => {
            validate(CHATGPT_ACCOUNT_ID_HEADER, Some(account_id))?;
            validate(OPENAI_ORGANIZATION_HEADER, None)?;
            validate(OPENAI_PROJECT_HEADER, None)
        }
        ActorInfo::Platform {
            organization_id, ..
        } => {
            validate(CHATGPT_ACCOUNT_ID_HEADER, None)?;
            validate(OPENAI_ORGANIZATION_HEADER, Some(organization_id))
        }
    }
}
