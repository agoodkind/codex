//! [ag] Only the user layer can set private project overrides.
use codex_config::ConfigLayerStack;
use codex_config::types::McpServerAuth;
use codex_config::types::McpServerConfig;
use codex_config::types::PluginsConfigToml;
use std::collections::HashMap;
use std::path::Path;

pub const PROJECTS: &str = "mcp_project_overrides";
pub const DIRECT: &str = "servers";

pub fn root(cwd: &Path) -> Option<String> {
    codex_git_utils::get_git_repo_root(cwd)
        .as_deref()
        .unwrap_or(cwd)
        .to_str()
        .map(str::to_owned)
}

pub fn source(plugin: Option<&str>) -> String {
    plugin.map_or_else(|| DIRECT.to_owned(), |id| format!("plugin:{id}"))
}

pub fn path(name: &str, plugin: Option<&str>) -> Vec<String> {
    let mut parts = Vec::new();
    if let Some(id) = plugin {
        parts.extend(["plugins".to_string(), id.to_string()]);
    }
    parts.extend(["mcp_servers".to_string(), name.to_string()]);
    parts
}

pub fn value<'a>(document: &'a toml::Value, parts: &[String]) -> Option<&'a toml::Value> {
    parts
        .iter()
        .try_fold(document, |table, part| table.get(part.as_str()))
}

pub fn locked(layers: &ConfigLayerStack, parts: &[String]) -> bool {
    layers.layers_low_to_high().any(|layer| {
        !matches!(
            layer.name,
            codex_config::ConfigLayerSource::User { .. }
                | codex_config::ConfigLayerSource::Project { .. }
        ) && value(&layer.config, parts).is_some()
    })
}

pub(super) fn apply(
    layers: &ConfigLayerStack,
    cwd: &Path,
    servers: &mut HashMap<String, McpServerConfig>,
    plugins: &mut PluginsConfigToml,
) {
    let Some(projects) = layers
        .get_active_user_layer()
        .and_then(|layer| layer.config.get(PROJECTS))
    else {
        return;
    };
    let Some(project) = root(cwd)
        .and_then(|root| projects.get(&root))
        .and_then(toml::Value::as_table)
    else {
        return;
    };
    for (owner, entries) in project {
        let Some(entries) = entries.as_table() else {
            continue;
        };
        for (name, setting) in entries {
            let Some(enabled) = setting.as_bool() else {
                continue;
            };
            let plugin = owner.strip_prefix("plugin:");
            if locked(layers, &path(name, plugin)) {
                continue;
            }
            if let Some(id) = plugin {
                let item = plugins
                    .plugins
                    .entry(id.to_owned())
                    .or_insert_with(empty_plugin);
                item.mcp_servers.entry(name.clone()).or_default().enabled = Some(enabled);
            } else if owner == DIRECT
                && let Some(server) = servers.get_mut(name)
                && !matches!(server.auth, McpServerAuth::EmaAuth)
            {
                server.enabled = enabled;
            }
        }
    }
}

fn empty_plugin() -> codex_config::types::PluginConfig {
    codex_config::types::PluginConfig {
        enabled: None,
        remote_plugin_id: None,
        release_id: None,
        auto_provision: None,
        mcp_servers: HashMap::new(),
        apps: HashMap::new(),
    }
}

pub(super) fn refresh_plugins(current: &mut PluginsConfigToml, incoming: &PluginsConfigToml) {
    for (id, plugin) in &mut current.plugins {
        for (name, policy) in &mut plugin.mcp_servers {
            policy.enabled = incoming
                .plugins
                .get(id)
                .and_then(|next| next.mcp_servers.get(name))
                .and_then(|item| item.enabled);
        }
    }
    for (id, plugin) in &incoming.plugins {
        for (name, policy) in &plugin.mcp_servers {
            if let Some(enabled) = policy.enabled {
                current
                    .plugins
                    .entry(id.clone())
                    .or_insert_with(empty_plugin)
                    .mcp_servers
                    .entry(name.clone())
                    .or_default()
                    .enabled = Some(enabled);
            }
        }
    }
}
