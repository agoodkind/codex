//! [ag] Plan approved loopback proxy routes before starting bridge processes.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PlannedProxyRoute {
    pub(super) env_key: String,
    pub(super) endpoint: SocketAddr,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProxyRoutePlan {
    pub(super) routes: Vec<PlannedProxyRoute>,
    pub(super) has_proxy_config: bool,
}

pub(super) fn plan_proxy_routes(
    env: &HashMap<String, String>,
    loopback_ports: &[u16],
) -> io::Result<ProxyRoutePlan> {
    let mut routes = Vec::new();
    let mut has_proxy_config = false;

    for (key, value) in env {
        if !is_proxy_env_key(key) {
            continue;
        }

        let trimmed = value.trim();
        if trimmed.is_empty() {
            continue;
        }
        has_proxy_config = true;

        let Some(endpoint) = parse_loopback_proxy_endpoint(trimmed) else {
            continue;
        };
        // Only the managed policy can authorize a bridge to this host port. An older controller
        // that supplied no port grants must fail closed even when the environment names a proxy.
        if loopback_ports.is_empty() {
            continue;
        }
        if !loopback_ports.contains(&endpoint.port()) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "proxy endpoint is outside the managed sandbox context",
            ));
        }
        routes.push(PlannedProxyRoute {
            env_key: key.clone(),
            endpoint,
        });
    }

    routes.sort_by(|left, right| left.env_key.cmp(&right.env_key));
    Ok(ProxyRoutePlan {
        routes,
        has_proxy_config,
    })
}

fn is_proxy_env_key(key: &str) -> bool {
    // Only exact key spellings overwritten by managed setup may nominate a host
    // socket. A caller-controlled mixed-case alias can otherwise create a second bridge.
    codex_network_proxy::PROXY_ENV_KEYS.contains(&key)
        && codex_network_proxy::PROXY_URL_ENV_KEYS
            .iter()
            .any(|url_key| key.eq_ignore_ascii_case(url_key))
}

fn parse_loopback_proxy_endpoint(proxy_url: &str) -> Option<SocketAddr> {
    let candidate = if proxy_url.contains("://") {
        proxy_url.to_string()
    } else {
        format!("http://{proxy_url}")
    };

    let parsed = Url::parse(&candidate).ok()?;
    let host = parsed.host_str()?;
    if !is_loopback_host(host) {
        return None;
    }

    let scheme = parsed.scheme().to_ascii_lowercase();
    let port = parsed
        .port()
        .unwrap_or_else(|| default_proxy_port(scheme.as_str()));
    if port == 0 {
        return None;
    }

    let ip = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        host.parse::<IpAddr>().ok()?
    };
    if ip.is_loopback() {
        Some(SocketAddr::new(ip, port))
    } else {
        None
    }
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

fn default_proxy_port(scheme: &str) -> u16 {
    match scheme {
        "https" => 443,
        "socks5" | "socks5h" | "socks4" | "socks4a" => 1080,
        _ => 80,
    }
}

pub(super) fn rewrite_proxy_env_value(proxy_url: &str, local_port: u16) -> Option<String> {
    let had_scheme = proxy_url.contains("://");
    let candidate = if had_scheme {
        proxy_url.to_string()
    } else {
        format!("http://{proxy_url}")
    };

    let mut parsed = Url::parse(&candidate).ok()?;
    parsed.set_host(Some("127.0.0.1")).ok()?;
    parsed.set_port(Some(local_port)).ok()?;
    let mut rewritten = parsed.to_string();
    if !had_scheme {
        rewritten = rewritten
            .strip_prefix("http://")
            .unwrap_or(rewritten.as_str())
            .to_string();
    }
    if !proxy_url.ends_with('/')
        && !proxy_url.contains('?')
        && !proxy_url.contains('#')
        && rewritten.ends_with('/')
    {
        rewritten.pop();
    }
    Some(rewritten)
}

#[cfg(test)]
mod tests;
