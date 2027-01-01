use super::*;

#[cfg(test)]
pub(super) fn resolve_bearer_token(
    server_name: &str,
    bearer_token_env_var: Option<&str>,
    credential_policy: McpCredentialPolicy,
) -> Result<Option<String>> {
    resolve_launch_bearer_token(server_name, bearer_token_env_var, credential_policy, None)
}

// [ag] Use each turn's credentials only when executor policy permits local access.
pub(super) fn resolve_launch_bearer_token(
    server_name: &str,
    bearer_token_env_var: Option<&str>,
    credential_policy: McpCredentialPolicy,
    launch_environment: Option<&EnvironmentSnapshot>,
) -> Result<Option<String>> {
    let Some(env_var) = bearer_token_env_var else {
        return Ok(None);
    };

    if credential_policy == McpCredentialPolicy::ExecutorOnly {
        return Err(anyhow!(
            "MCP server '{server_name}' requires executor-side environment credential resolution; update the executor to a version that supports it (host fallback is disabled)"
        ));
    }

    let token = if let Some(snapshot) = launch_environment.filter(|snapshot| snapshot.is_managed())
    {
        snapshot
            .vars()
            .get(env_var)
            .cloned()
            .ok_or(env::VarError::NotPresent)
    } else {
        env::var(env_var)
    };
    match token {
        Ok(value) => {
            if value.is_empty() {
                Err(anyhow!(
                    "Environment variable {env_var} for MCP server '{server_name}' is empty"
                ))
            } else {
                Ok(Some(value))
            }
        }
        Err(env::VarError::NotPresent) => Err(anyhow!(
            "Environment variable {env_var} for MCP server '{server_name}' is not set"
        )),
        Err(env::VarError::NotUnicode(_)) => Err(anyhow!(
            "Environment variable {env_var} for MCP server '{server_name}' contains invalid Unicode"
        )),
    }
}
