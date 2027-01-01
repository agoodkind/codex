use super::*;

pub(super) fn catalog_dispatch_target(request_url: &str) -> &'static str {
    CatalogLookupPurpose::dispatch_target(|expected| {
        let (Ok(expected), Ok(request)) = (url::Url::parse(expected), url::Url::parse(request_url))
        else {
            return false;
        };
        if expected[..url::Position::AfterPath] != request[..url::Position::AfterPath] {
            return false;
        }
        if expected.query().is_none() {
            return true;
        }
        let mut values_by_key = HashMap::<_, (Vec<_>, Vec<_>)>::new();
        for (key, value) in expected.query_pairs() {
            let (configured, _) = values_by_key.entry(key).or_default();
            configured.push(value);
        }
        for (key, value) in request.query_pairs() {
            if let Some((_, sent)) = values_by_key.get_mut(&key) {
                sent.push(value);
            }
        }
        values_by_key
            .values()
            .all(|(configured, sent)| match configured.as_slice() {
                // The builder can append the same provider parameter or client_version again.
                [value] => !sent.is_empty() && sent.iter().all(|sent_value| sent_value == value),
                _ => sent == configured,
            })
    })
}

pub(super) fn supports_gateway_catalog(info: &ModelProviderInfo) -> bool {
    if info.is_openai() {
        return false;
    }
    let Some(base) = info
        .base_url
        .as_deref()
        .and_then(|url| codex_http_client::validate_endpoint_url(url, "base_url").ok())
    else {
        return false;
    };
    match info.model_catalog_url.as_deref() {
        Some(url) => codex_http_client::validate_endpoint_url(url, "model_catalog_url")
            .is_ok_and(|url| url.origin() == base.origin()),
        None => base.scheme() == "https" && base.query().is_none(),
    }
}

pub(super) fn is_provider_catalog(info: &ModelProviderInfo) -> bool {
    info.model_catalog_url.is_some() || supports_gateway_catalog(info) || info.env_key.is_some()
}
