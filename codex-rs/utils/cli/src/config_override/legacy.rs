use super::*;

pub(super) fn legacy_field(parent: &str, segment: &str) -> Result<String, String> {
    let path = if parent.is_empty() {
        segment.to_string()
    } else {
        format!("{parent}.{segment}")
    };
    let suffix = path.strip_prefix("profiles.*.").unwrap_or(&path);
    if let Some((_, replacement)) = codex_protocol::config_types::REMOVED_FORK_SETTINGS
        .iter()
        .find(|(old, _)| *old == suffix)
    {
        return Err(format!("Replace {path} with {replacement} in -c/--config."));
    }
    let fields = crate::legacy_fields::fields(parent);
    if fields == "**" {
        return Ok(parent.to_owned());
    }
    let separator = if parent.is_empty() { "" } else { "." };
    let name = fields
        .split_ascii_whitespace()
        .find(|name| *name == segment)
        .or_else(|| fields.split_ascii_whitespace().find(|name| *name == "*"))
        .ok_or_else(|| format!(
            "unknown configuration field `{parent}{separator}{segment}` for -c/--config. Use a dedicated flag or set the key in config.toml."
        ))?;
    Ok(format!("{parent}{separator}{name}"))
}

pub(super) fn name_guardian_positions(
    path: &str,
    value: &mut Value,
    validating: bool,
) -> Result<(), String> {
    let path = match path.strip_prefix("profiles.") {
        Some(profile) => profile.split_once('.').map_or("", |(_, key)| key),
        None => path,
    };
    if matches!(
        path,
        "features.guardianv3" | "features.guardianv3.housekeeper" | "features.guardianv3.reviewer"
    ) && let Value::Array(items) = value
    {
        let mut fields = crate::legacy_fields::fields(path).split_ascii_whitespace();
        // Arrays replace lower layers. Only the housekeeper layout changed
        // (batch_limit was inserted before batch_timeout_ms).
        if !validating && path != "features.guardianv3.housekeeper" {
            for (item, field) in items.iter_mut().zip(fields) {
                name_guardian_positions(&format!("{path}.{field}"), item, validating)?;
            }
            return Ok(());
        }
        let mut table = toml::Table::new();
        for item in std::mem::take(items) {
            let field = fields
                .next()
                .ok_or_else(|| format!("too many positional fields for `{path}` in -c/--config"))?;
            table.insert(field.to_string(), item);
        }
        *value = Value::Table(table);
    }
    if let Value::Table(table) = value {
        for (name, child) in table.iter_mut() {
            let child_path = match (path, name.as_str()) {
                ("profiles", _) => "",
                ("", "features") => "features",
                ("features", "guardianv3") => "features.guardianv3",
                ("features.guardianv3", "housekeeper") => "features.guardianv3.housekeeper",
                ("features.guardianv3", "reviewer") => "features.guardianv3.reviewer",
                _ => continue,
            };
            name_guardian_positions(child_path, child, validating)?;
        }
    }
    Ok(())
}

pub(super) fn collect_legacy_keys(
    path: &str,
    value: &Value,
    keys: &mut BTreeSet<String>,
) -> Result<(), String> {
    match value {
        Value::Table(table) if !table.is_empty() && crate::legacy_fields::fields(path) != "**" => {
            for (name, child) in table {
                collect_legacy_keys(&legacy_field(path, name)?, child, keys)?;
            }
        }
        Value::Array(items) if !items.is_empty() => {
            let path = if path == "model_providers" {
                "model_providers.*"
            } else {
                path
            };
            for item in items {
                collect_legacy_keys(path, item, keys)?;
            }
        }
        _ => {
            // Coalesce frozen loader and serde aliases only for key reporting.
            let key = match path {
                "agents.max_threads" => "agents.max_concurrent_threads_per_session",
                "memories.no_memories_if_mcp_or_web_search" => {
                    "memories.disable_on_external_context"
                }
                "tui.whimsy" => "tui.effects.starfield",
                "ghost_snapshot.ignore_untracked_files_over_bytes" => {
                    "ghost_snapshot.ignore_large_untracked_files"
                }
                "ghost_snapshot.large_untracked_dir_warning_threshold" => {
                    "ghost_snapshot.ignore_large_untracked_dirs"
                }
                _ => path,
            };
            keys.insert(key.to_owned());
        }
    }
    Ok(())
}
