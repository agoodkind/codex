use super::merge_toml_values_at_path;
use toml::Value as TomlValue;

pub(super) fn merge(base: &mut TomlValue, overlay: &TomlValue, path: &mut Vec<String>) -> bool {
    // [ag] Merge configured model details by ID without replacing sibling entries.
    if matches!(path.as_slice(), [providers, _, models] if providers == "model_providers" && models == "models")
        && let Some(base_models) = base.as_array_mut()
        && let Some(rows) = overlay.as_array()
    {
        for row in rows {
            let id = row.get("id").and_then(TomlValue::as_str);
            if let Some(prior) = base_models
                .iter_mut()
                .find(|item| id.is_some() && item.get("id").and_then(TomlValue::as_str) == id)
            {
                merge_toml_values_at_path(prior, row.clone(), path);
            } else {
                base_models.push(row.clone());
            }
        }
        return true;
    }
    false
}
