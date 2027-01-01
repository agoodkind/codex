use super::*;

pub(in super::super) fn identify(
    key: &McpServerKey,
    source: &McpServerSource,
    config: &McpServerConfig,
    home: &Path,
) -> Option<DesktopTool> {
    let McpServerTransportConfig::Stdio {
        command,
        args,
        env,
        env_vars,
        cwd,
        ..
    } = &config.transport
    else {
        return None;
    };
    if !config.is_local_environment() {
        return None;
    }
    let cwd = cwd.as_ref().map(|value| Path::new(value.as_str()));
    let source = match source {
        McpServerSource::Config => Source::Config,
        McpServerSource::Plugin(plugin) | McpServerSource::SelectedPlugin(plugin) => {
            Source::Plugin(plugin.plugin_id())
        }
        McpServerSource::Compatibility { .. } | McpServerSource::Extension { .. } => return None,
    };
    Registration {
        name: key.name(),
        source,
        command,
        args,
        cwd,
        env: env.as_ref(),
    }
    .identify(home, env_vars.iter().map(McpServerEnvVar::name))
}

pub(in super::super) fn reuse(
    hosts: &mut HashMap<McpServerKey, ToolHost>,
    servers: &HashMap<McpServerKey, super::super::McpServerView>,
    config: &McpConfig,
    previous: &McpConnectionSet,
    retry_only: bool,
) {
    let Some(old_config) = &previous.config else {
        return;
    };
    if old_config.host_cwd != config.host_cwd
        || old_config.approval_policy.value() != config.approval_policy.value()
        || old_config.codex_home != config.codex_home
    {
        return;
    }
    for (key, old) in &previous.tool_hosts {
        if let Some(view) = servers.get(key)
            && let Some(prior) = previous.server(key)
            && Arc::ptr_eq(&view.connection, &prior.connection)
            && old_config.permission_profile_for_server(key)
                == config.permission_profile_for_server(key)
        {
            let current = hosts.get_mut(key);
            let reuse =
                desktop::reuse(old.tool, current.as_ref().map(|host| host.tool), retry_only);
            match (reuse, current) {
                (Reuse::Host, _) => {
                    hosts.insert(key.clone(), old.clone());
                }
                (Reuse::Session, Some(host)) => host.session = Arc::clone(&old.session),
                _ => {}
            }
        }
    }
}
