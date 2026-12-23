//! [ag] Fork additions to `server`.

use super::*;
use codex_protocol::launch_environment::EnvironmentSnapshot;

// [ag] Compare only variables that each local MCP process or HTTP client reads.
pub(crate) fn launch_inputs(
    config: &McpServerConfig,
    snapshot: &EnvironmentSnapshot,
) -> Vec<(String, Option<OsString>)> {
    if !config.is_local_environment() || !snapshot.is_managed() {
        return referenced_environment_variables(config);
    }
    let mut names = Vec::new();
    let subprocess_vars = match &config.transport {
        McpServerTransportConfig::Stdio { env_vars, env, .. } => {
            Some((env_vars.as_slice(), env.as_ref()))
        }
        McpServerTransportConfig::StreamableHttp {
            bearer_token_env_var,
            env_http_headers,
            http_headers_helper,
            ..
        } => {
            names.extend(bearer_token_env_var.iter().map(String::as_str));
            names.extend(
                env_http_headers
                    .iter()
                    .flat_map(|headers| headers.values().map(String::as_str)),
            );
            http_headers_helper
                .as_ref()
                .map(|helper| (helper.env_vars.as_deref().unwrap_or_default(), None))
        }
    };
    if let Some((env_vars, overrides)) = subprocess_vars {
        let inherited = |name: &&str| overrides.is_none_or(|env| !env.contains_key(*name));
        for name in codex_rmcp_client::local_mcp_env_names().filter(inherited) {
            names.push(name);
        }
        names.extend(
            env_vars
                .iter()
                .filter(|var| !var.is_remote_source())
                .map(|var| var.name())
                .filter(inherited),
        );
    }
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            (
                name.to_owned(),
                codex_rmcp_client::mcp_env_var(Some(snapshot), name),
            )
        })
        .collect()
}
