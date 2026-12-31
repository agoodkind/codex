//! [ag] Preserve fields the caller omits and clear only fields the caller explicitly removes.

use codex_model_provider_info::uses_builtin_auth;
use toml::Value as TomlValue;

pub fn validate_new_id(id: &str, taken: impl FnOnce(&str) -> bool) -> Result<(), &'static str> {
    if !super::valid_id(id) || taken(id) {
        return Err("Enter a unique provider ID without surrounding spaces.");
    }
    Ok(())
}

pub fn provider_name<'a>(
    name: Option<&'a str>,
    existing_name: Option<&'a str>,
    new_id: Option<&'a str>,
    provider_id: Option<&'a str>,
) -> Result<&'a str, &'static str> {
    let name = name
        .map(str::trim)
        .or(existing_name)
        .or(new_id)
        .or(provider_id)
        .filter(|name| !name.trim().is_empty() || provider_id.is_some())
        .ok_or("Enter a provider name.")?;
    // Legacy names select built-in authentication even on a custom provider.
    if uses_builtin_auth(name) || (name.is_empty() && provider_id.is_some_and(uses_builtin_auth)) {
        return Err(
            "This name is reserved for a built-in provider. Enter a different custom provider name.",
        );
    }
    Ok(name)
}

pub type PatchField = (&'static str, Option<serde_json::Value>);

pub fn patch_fields<const N: usize>(
    requested: [(&'static str, &Option<Option<String>>); N],
) -> Vec<PatchField> {
    requested
        .into_iter()
        .filter_map(|(field, value)| {
            value
                .as_ref()
                .map(|value| (field, value.as_deref().map(|s| s.trim().into())))
        })
        .collect()
}

pub fn model_fields(
    fields: &mut Vec<PatchField>,
    existing: Option<&TomlValue>,
    discover_models: Option<bool>,
    models: Option<&[String]>,
    name: Option<&str>,
) -> Result<(), &'static str> {
    if let Some(enabled) = discover_models {
        fields.push(("discover_models", Some(enabled.into())));
    }
    if let Some(ids) = models {
        if ids
            .iter()
            .any(|id| id.trim().is_empty() || id.contains(','))
        {
            return Err("Enter model IDs separated by commas.");
        }
        // Keep settings for unchanged IDs, including per-model reasoning overrides.
        let existing_models = existing.and_then(|provider| provider.get("models")?.as_array());
        let rows: Vec<_> = ids
            .iter()
            .map(|id| {
                let row = existing_models.and_then(|models| {
                    models
                        .iter()
                        .find(|row| row.get("id").and_then(TomlValue::as_str) == Some(id.as_str()))
                });
                match row {
                    Some(existing) => serde_json::json!(existing),
                    None => serde_json::json!({"id":id}),
                }
            })
            .collect();
        fields.push(("models", (!rows.is_empty()).then(|| rows.into())));
    }
    if let Some(name) = name {
        fields.push(("name", (!name.is_empty()).then(|| name.into())));
    }
    Ok(())
}
