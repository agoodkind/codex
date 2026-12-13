//! Credential resolution must retain executor provenance when host fallback is considered.

use super::resolve_bearer_token;
use crate::server::McpCredentialPolicy;
use pretty_assertions::assert_eq;

#[test]
fn executor_credentials_reject_host_fallback_for_arbitrary_environment_names() {
    for env_var in ["PATH", "MCP_UNPROTECTED_TEST_TOKEN"] {
        let error = resolve_bearer_token("docs", Some(env_var), McpCredentialPolicy::ExecutorOnly)
            .expect_err("executor credential names must never resolve on the host");

        assert_eq!(
            error.to_string(),
            "MCP server 'docs' requires executor-side environment credential resolution; update the executor to a version that supports it (host fallback is disabled)",
        );
    }
}

#[test]
fn servers_without_environment_credentials_do_not_require_host_fallback() {
    for policy in [
        McpCredentialPolicy::ExecutorOnly,
        McpCredentialPolicy::HostFallbackAllowed,
    ] {
        assert_eq!(
            resolve_bearer_token("docs", /*bearer_token_env_var*/ None, policy)
                .expect("a server without an environment credential needs no resolution"),
            None,
        );
    }
}

// [ag] Removing a credential must not restore its value from daemon startup.
#[test]
fn ag_local_mcp_uses_the_turn_bearer_token() -> anyhow::Result<()> {
    use codex_protocol::launch_environment::EnvironmentSnapshot;
    use std::collections::HashMap;

    let active = EnvironmentSnapshot::from_vars(HashMap::from([("PATH".into(), "fixture".into())]));
    let next = EnvironmentSnapshot::from_vars(HashMap::new());
    let resolve = |snapshot| {
        super::resolve_launch_bearer_token(
            "docs",
            Some("PATH"),
            McpCredentialPolicy::HostFallbackAllowed,
            Some(snapshot),
        )
    };
    assert!(resolve(&next).unwrap_err().to_string().contains("not set"));
    assert_eq!(resolve(&active)?.as_deref(), Some("fixture"));
    assert!(
        super::resolve_launch_bearer_token(
            "docs",
            Some("PATH"),
            McpCredentialPolicy::ExecutorOnly,
            Some(&active),
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn configured_credentials_retain_host_environment_resolution() {
    // PATH is nonsecret and read without changing the process environment.
    let expected = match std::env::var("PATH") {
        Ok(value) if value.is_empty() => {
            Err("Environment variable PATH for MCP server 'docs' is empty".to_string())
        }
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => {
            Err("Environment variable PATH for MCP server 'docs' is not set".to_string())
        }
        Err(std::env::VarError::NotUnicode(_)) => Err(
            "Environment variable PATH for MCP server 'docs' contains invalid Unicode".to_string(),
        ),
    };

    assert_eq!(
        resolve_bearer_token(
            "docs",
            Some("PATH"),
            McpCredentialPolicy::HostFallbackAllowed
        )
        .map_err(|error| error.to_string()),
        expected,
    );
}
