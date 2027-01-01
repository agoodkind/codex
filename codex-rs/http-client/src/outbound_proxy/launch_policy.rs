//! [ag] Select the route and bypass rules from a captured launch environment.

use super::EnvSource;
use super::OutboundProxyRoute;
use super::ProcessEnv;
use super::proxy_resolution_url;

// [ag] Give the transport a concrete route. Its automatic discovery reads stale exports.
pub(super) fn launch_proxy_route(request_url: &str) -> OutboundProxyRoute {
    if codex_launch_environment::var_os("REQUEST_METHOD").is_some() {
        return OutboundProxyRoute::Direct;
    }
    resolve_env_proxy_route(&ProcessEnv, EnvProxyKind::from_request_url(request_url))
}

// The WebSocket dialer consults the process environment if a bypass list remains.
pub(super) fn apply_launch_bypass(
    route: OutboundProxyRoute,
    request_url: &str,
) -> OutboundProxyRoute {
    if codex_launch_environment::snapshot().is_none() {
        return route;
    }
    let OutboundProxyRoute::Proxy {
        url,
        no_proxy: Some(exclusions),
    } = route
    else {
        return route;
    };
    let Ok(uri) = proxy_resolution_url(request_url).parse::<http::Uri>() else {
        return OutboundProxyRoute::Direct;
    };
    let matcher = hyper_util::client::proxy::matcher::Matcher::builder()
        .all("http://proxy.invalid")
        .no(exclusions)
        .build();
    if matcher.intercept(&uri).is_none() {
        OutboundProxyRoute::Direct
    } else {
        OutboundProxyRoute::Proxy {
            url,
            no_proxy: None,
        }
    }
}

pub(super) fn resolve_env_proxy_route(
    env: &dyn EnvSource,
    env_proxy_kind: EnvProxyKind,
) -> OutboundProxyRoute {
    let proxy_url = match env_proxy_kind {
        EnvProxyKind::Https => {
            proxy_env_value(env, "HTTPS_PROXY").or_else(|| proxy_env_value(env, "ALL_PROXY"))
        }
        EnvProxyKind::SecureWebSocket => proxy_env_value(env, "HTTPS_PROXY")
            .or_else(|| proxy_env_value(env, "HTTP_PROXY"))
            .or_else(|| proxy_env_value(env, "ALL_PROXY")),
        EnvProxyKind::Http => {
            proxy_env_value(env, "HTTP_PROXY").or_else(|| proxy_env_value(env, "ALL_PROXY"))
        }
        EnvProxyKind::Other => proxy_env_value(env, "ALL_PROXY"),
    };
    match proxy_url {
        Some(url) => OutboundProxyRoute::Proxy {
            url,
            no_proxy: proxy_env_value(env, "NO_PROXY"),
        },
        None => OutboundProxyRoute::Direct,
    }
}

#[derive(Clone, Copy)]
pub(super) enum EnvProxyKind {
    Http,
    Https,
    SecureWebSocket,
    Other,
}

impl EnvProxyKind {
    pub(super) fn from_request_url(request_url: &str) -> Self {
        let scheme = request_url
            .parse::<http::Uri>()
            .ok()
            .and_then(|uri| uri.scheme_str().map(str::to_ascii_lowercase));
        match scheme.as_deref() {
            Some("http" | "ws") => Self::Http,
            Some("https") => Self::Https,
            Some("wss") => Self::SecureWebSocket,
            Some(_) | None => Self::Other,
        }
    }
}

pub(super) fn proxy_env_value(env: &dyn EnvSource, upper: &str) -> Option<String> {
    let lower = upper.to_ascii_lowercase();
    env.var(upper)
        .or_else(|| env.var(&lower))
        .filter(|value| !value.is_empty())
}
