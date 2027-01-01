use super::*;

pub(super) fn merge_configured_plugins_with_remote_installed(
    mut configured_plugins: HashMap<String, PluginConfig>,
    extra_plugins: HashMap<String, PluginConfig>,
    store: &PluginStore,
    remote_global_catalog_active: bool,
) -> HashMap<String, PluginConfig> {
    if remote_global_catalog_active {
        // Older Desktop clients can still sync bundled Sites to an independently updated
        // SSH app-server. A cached remote install takes precedence, even when disabled.
        if extra_plugins.contains_key("sites@openai-curated-remote") {
            configured_plugins.remove("sites@openai-bundled");
        }
        if extra_plugins.contains_key("visualize@openai-curated-remote") {
            configured_plugins.remove("visualize@openai-bundled");
        }
        configured_plugins.retain(|plugin_key, _| match PluginId::parse(plugin_key) {
            Ok(plugin_id) => plugin_id.marketplace_name != crate::OPENAI_CURATED_MARKETPLACE_NAME,
            Err(_) => true,
        });
        for (plugin_key, plugin_config) in extra_plugins {
            merge_remote_plugin_config(&mut configured_plugins, plugin_key, plugin_config);
        }
        return configured_plugins;
    }

    let mut local_curated_installed_plugin_keys = HashMap::<String, Vec<String>>::new();
    for plugin_key in configured_plugins.keys() {
        let Ok(plugin_id) = PluginId::parse(plugin_key) else {
            continue;
        };
        if plugin_id.marketplace_name != crate::OPENAI_CURATED_MARKETPLACE_NAME
            || store.active_plugin_version(&plugin_id).is_none()
        {
            continue;
        }
        local_curated_installed_plugin_keys
            .entry(plugin_id.plugin_name)
            .or_default()
            .push(plugin_key.clone());
    }

    for (plugin_key, plugin_config) in extra_plugins {
        let remote_curated_plugin_name = installed_plugin_name_for_marketplace(
            &plugin_key,
            REMOTE_GLOBAL_MARKETPLACE_NAME,
            store,
        );
        let local_curated_plugin_keys = remote_curated_plugin_name
            .as_ref()
            .and_then(|plugin_name| local_curated_installed_plugin_keys.get(plugin_name));

        if local_curated_plugin_keys.is_some() {
            continue;
        }

        merge_remote_plugin_config(&mut configured_plugins, plugin_key, plugin_config);
    }

    configured_plugins
}

fn merge_remote_plugin_config(
    configured_plugins: &mut HashMap<String, PluginConfig>,
    plugin_key: String,
    mut remote_plugin_config: PluginConfig,
) {
    if let Some(configured_plugin) = configured_plugins.get(&plugin_key) {
        remote_plugin_config
            .mcp_servers
            .clone_from(&configured_plugin.mcp_servers);
    }
    configured_plugins.insert(plugin_key, remote_plugin_config);
}
