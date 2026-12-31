use super::*;
use pretty_assertions::assert_eq;

// [ag] Ignore exports that a registered server does not use.
#[test]
fn ag_refresh_mcp_only_for_effective_launch_changes() -> anyhow::Result<()> {
    let mut runtime = McpRuntime::empty(true);
    let mut config = crate::mcp::tests::test_mcp_config(std::env::temp_dir());
    let mut catalog = config.mcp_server_catalog.to_builder();
    catalog.register(crate::McpServerRegistration::from_config(
        "sample".into(),
        serde_json::from_value(serde_json::json!({
            "command": "sample",
            "env": {"PATH": "/fixed"},
            "env_vars": ["EXPLICIT"],
        }))?,
    ));
    config.mcp_server_catalog = catalog.build();
    let mut state = runtime.current.into_inner();
    Arc::get_mut(&mut state).expect("new runtime").config = Some(Arc::new(config));
    runtime.current = ArcSwap::new(state);

    let mut exports = HashMap::from([("PATH".into(), "/tools".into())]);
    let first = EnvironmentSnapshot::from_vars(exports.clone());
    runtime.set_launch_environment(&first);
    assert!(!runtime.set_launch_environment(&first));
    exports.insert("PATH".into(), "/other".into());
    assert!(!runtime.set_launch_environment(&EnvironmentSnapshot::from_vars(exports.clone())));
    exports.insert("EXPLICIT".into(), "configured".into());
    assert!(runtime.set_launch_environment(&EnvironmentSnapshot::from_vars(exports.clone())));
    exports.remove("EXPLICIT");
    assert!(runtime.set_launch_environment(&EnvironmentSnapshot::from_vars(exports)));
    Ok(())
}

#[tokio::test]
async fn ag_apps_detects_new_changed_and_removed_tokens() {
    let mut runtime = McpRuntime::empty(true);
    let mut config = crate::mcp::tests::test_mcp_config(std::env::temp_dir());
    let apps = || crate::mcp::codex_apps_mcp_server_config("https://chatgpt.com", None, None);
    let empty = EnvironmentSnapshot::from_vars(HashMap::new());
    let mut catalog = config.mcp_server_catalog.to_builder();
    catalog.register(crate::McpServerRegistration::from_compatibility(
        crate::CODEX_APPS_MCP_SERVER_NAME.into(),
        "apps",
        empty.clone().scope(async { apps() }).await,
    ));
    config.mcp_server_catalog = catalog.build();
    let mut state = runtime.current.into_inner();
    Arc::get_mut(&mut state).unwrap().config = Some(Arc::new(config));
    runtime.current = ArcSwap::new(state);
    runtime.set_launch_environment(&empty);

    let name = crate::mcp::CODEX_CONNECTORS_TOKEN_ENV_VAR;
    let mut exports = HashMap::new();
    for (key, value, changed) in [
        (name, "first", true),
        ("PATH", "/tools", false),
        (name, "second", true),
        (name, "", true),
    ] {
        if value.is_empty() {
            exports.remove(key);
        } else {
            exports.insert(key.to_string(), value.to_string());
        }
        let launch = EnvironmentSnapshot::from_vars(exports.clone());
        assert_eq!(runtime.set_launch_environment(&launch), changed);
        let config = launch.scope(async { apps() }).await;
        let McpServerTransportConfig::StreamableHttp {
            bearer_token_env_var,
            ..
        } = config.transport
        else {
            panic!("expected an HTTP client");
        };
        assert_eq!(
            bearer_token_env_var.as_deref(),
            exports.contains_key(name).then_some(name)
        );
    }
}
