use super::*;
use pretty_assertions::assert_eq;

#[test]
fn recognizes_only_proxy_url_keys_written_by_managed_setup() {
    assert_eq!(is_proxy_env_key("HTTP_PROXY"), true);
    assert_eq!(is_proxy_env_key("http_proxy"), true);
    assert_eq!(is_proxy_env_key("WS_PROXY"), true);
    assert_eq!(is_proxy_env_key("wss_proxy"), true);
    assert_eq!(is_proxy_env_key("HtTp_PrOxY"), false);
    assert_eq!(is_proxy_env_key("pip_proxy"), false);
    assert_eq!(is_proxy_env_key("PATH"), false);
}

#[test]
fn parses_loopback_proxy_endpoint() {
    let endpoint = parse_loopback_proxy_endpoint("http://127.0.0.1:43128");
    assert_eq!(
        endpoint,
        Some(
            "127.0.0.1:43128"
                .parse::<SocketAddr>()
                .expect("valid socket")
        )
    );
}

#[test]
fn ignores_non_loopback_proxy_endpoint() {
    assert_eq!(
        parse_loopback_proxy_endpoint("http://example.com:3128"),
        None
    );
}

#[test]
fn plan_proxy_routes_only_includes_permitted_loopback_endpoints() -> std::io::Result<()> {
    let mut env = HashMap::new();
    env.insert(
        "HTTP_PROXY".to_string(),
        "http://127.0.0.1:43128".to_string(),
    );
    env.insert(
        "HTTPS_PROXY".to_string(),
        "http://example.com:3128".to_string(),
    );
    env.insert(
        "HtTp_PrOxY".to_string(),
        "http://127.0.0.1:32102".to_string(),
    );
    env.insert("PATH".to_string(), "/usr/bin".to_string());

    assert!(plan_proxy_routes(&env, &[])?.routes.is_empty());
    let plan = plan_proxy_routes(&env, &[43128])?;
    assert_eq!(plan.has_proxy_config, true);
    assert_eq!(plan.routes.len(), 1);
    assert_eq!(plan.routes[0].env_key, "HTTP_PROXY");
    assert_eq!(
        plan.routes[0].endpoint,
        "127.0.0.1:43128"
            .parse::<SocketAddr>()
            .expect("valid socket")
    );
    env.insert("ALL_PROXY".into(), "http://127.0.0.1:32102".into());
    assert_eq!(
        plan_proxy_routes(&env, &[43128])
            .expect_err("a recognized ungranted endpoint must reject the entire plan")
            .kind(),
        std::io::ErrorKind::PermissionDenied
    );
    Ok(())
}

#[test]
fn rewrites_proxy_url_to_local_loopback_port() {
    let rewritten = rewrite_proxy_env_value("socks5h://127.0.0.1:8081", /*local_port*/ 43210)
        .expect("rewritten value");
    assert_eq!(rewritten, "socks5h://127.0.0.1:43210");
}

#[test]
fn default_proxy_ports_match_expected_schemes() {
    assert_eq!(default_proxy_port("http"), 80);
    assert_eq!(default_proxy_port("https"), 443);
    assert_eq!(default_proxy_port("socks5h"), 1080);
}
