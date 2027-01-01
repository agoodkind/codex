use super::*;

pub fn mcp_env_var(snapshot: Option<&EnvironmentSnapshot>, name: &str) -> Option<OsString> {
    if let Some(snapshot) = snapshot.filter(|snapshot| snapshot.is_managed()) {
        snapshot.vars().get(name).map(OsString::from)
    } else {
        env::var_os(name)
    }
}

#[cfg(test)]
pub(crate) fn create_env_for_mcp_server(
    extra_env: Option<HashMap<OsString, OsString>>,
    env_vars: &[McpServerEnvVar],
) -> Result<HashMap<OsString, OsString>> {
    local_mcp_environment(&EnvironmentSnapshot::current(), extra_env, env_vars)
}

pub fn local_mcp_env_names() -> impl Iterator<Item = &'static str> {
    DEFAULT_ENV_VARS.iter().copied().chain(CUSTOM_CA_ENV_KEYS)
}

pub fn local_mcp_environment(
    snapshot: &EnvironmentSnapshot,
    extra_env: Option<HashMap<OsString, OsString>>,
    env_vars: &[McpServerEnvVar],
) -> Result<HashMap<OsString, OsString>> {
    let additional_env_vars = local_stdio_env_var_names(env_vars)?;
    let mut env: HashMap<OsString, OsString> = DEFAULT_ENV_VARS
        .iter()
        .copied()
        .chain(additional_env_vars)
        .filter_map(|var| {
            mcp_env_var(Some(snapshot), var).map(|value| (OsString::from(var), value))
        })
        .collect();
    for name in CUSTOM_CA_ENV_KEYS {
        let Some(value) = mcp_env_var(Some(snapshot), name) else {
            continue;
        };
        if value.is_empty() {
            continue;
        }
        let value = std::path::absolute(value)?.into_os_string();
        #[cfg(windows)]
        env.retain(|key, _| !key.to_string_lossy().eq_ignore_ascii_case(name));
        env.insert(OsString::from(name), value);
    }
    for (name, value) in extra_env.unwrap_or_default() {
        if cfg!(windows)
            || name.to_str().is_some_and(|name| {
                CUSTOM_CA_ENV_KEYS
                    .iter()
                    .any(|ca_name| ca_name.eq_ignore_ascii_case(name))
            })
        {
            env.retain(|key, _| {
                !key.to_string_lossy()
                    .eq_ignore_ascii_case(&name.to_string_lossy())
            });
        }
        env.insert(name, value);
    }
    env.retain(|name, _| {
        name.to_str()
            .is_none_or(|name| !is_non_inheritable_env_var(name))
    });
    Ok(env)
}

pub(crate) fn create_env_overlay_for_remote_mcp_server(
    extra_env: Option<HashMap<OsString, OsString>>,
    env_vars: &[McpServerEnvVar],
) -> HashMap<OsString, OsString> {
    // Remote stdio should inherit PATH/HOME/etc. from the executor side, not
    // from the orchestrator process. Only forward variables explicitly named
    // by the MCP config plus literal env overrides from that config.
    let mut env: HashMap<OsString, OsString> = env_vars
        .iter()
        .filter(|var| !var.is_remote_source())
        .filter_map(|var| env::var_os(var.name()).map(|value| (OsString::from(var.name()), value)))
        .chain(extra_env.unwrap_or_default())
        .collect();
    env.retain(|name, _| {
        name.to_str()
            .is_none_or(|name| !is_non_inheritable_env_var(name))
    });
    env
}

pub(crate) fn remote_mcp_env_var_names(env_vars: &[McpServerEnvVar]) -> Vec<String> {
    env_vars
        .iter()
        .filter(|var| var.is_remote_source())
        .filter(|var| !is_non_inheritable_env_var(var.name()))
        .map(|var| var.name().to_string())
        .collect()
}

fn local_stdio_env_var_names(env_vars: &[McpServerEnvVar]) -> Result<impl Iterator<Item = &str>> {
    if let Some(remote_var) = env_vars.iter().find(|var| var.is_remote_source()) {
        return Err(anyhow!(
            "env_vars entry `{}` uses source `remote`, which requires remote MCP stdio",
            remote_var.name()
        ));
    }
    Ok(env_vars
        .iter()
        .map(McpServerEnvVar::name)
        .filter(|name| !is_non_inheritable_env_var(name)))
}
