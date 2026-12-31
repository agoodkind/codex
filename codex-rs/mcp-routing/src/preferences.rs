//! [ag] Match user project overrides to direct and plugin registrations.

pub const PROJECTS: &str = "mcp_project_overrides";
pub const DIRECT: &str = "servers";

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

pub struct Override<'a> {
    pub plugin: Option<&'a str>,
    pub name: &'a str,
    pub enabled: bool,
}

pub fn overrides<'a>(
    project: &'a toml::Table,
    locked: impl Fn(&[String]) -> bool + 'a,
) -> impl Iterator<Item = Override<'a>> + 'a {
    project
        .iter()
        .filter_map(|(owner, entries)| {
            let plugin = owner.strip_prefix("plugin:");
            if plugin.is_none() && owner != DIRECT {
                return None;
            }
            Some((plugin, entries.as_table()?))
        })
        .flat_map(|(plugin, entries)| {
            entries.iter().filter_map(move |(name, setting)| {
                Some(Override {
                    plugin,
                    name,
                    enabled: setting.as_bool()?,
                })
            })
        })
        .filter(move |setting| !locked(&path(setting.name, setting.plugin)))
}
