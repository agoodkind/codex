//! [ag] Read both provider formats and validate provider edits without changing the configuration file.

use codex_model_provider_info::ModelProviderInfo;
use serde::Deserialize;
use serde::Deserializer;
use std::collections::HashMap;
use std::io;
use toml::Value as TomlValue;

pub mod edit;
pub mod patch;
pub mod resume; // [ag]
#[cfg(test)]
mod tests;

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

// [ag] Version 0.179.0+ag.38 stored providers in a list with an explicit ID.
#[derive(Deserialize)]
struct ProviderEntry {
    id: String,
    #[serde(flatten)]
    provider: ModelProviderInfo,
}

/// [ag] Key provider entries by ID before merging layers. OpenAI's clients share this file
/// and read `[model_providers.<id>]`. Keep accepting the `[[model_providers]]` list that
/// version 0.179.0+ag.38 requires.
pub fn index_provider_entries(config: &mut toml::Value) -> std::io::Result<()> {
    use std::io::Error;
    use std::io::ErrorKind;
    let Some(providers) = config.get_mut("model_providers") else {
        return Ok(());
    };
    if let Some(table) = providers.as_table() {
        return table.values().try_for_each(validate_provider_models);
    }
    let rows = providers.as_array_mut().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidData,
            "Define each provider under [model_providers.<id>].",
        )
    })?;
    let mut indexed = toml::Table::new();
    for mut row in std::mem::take(rows) {
        let id = row
            .as_table_mut()
            .and_then(|table| table.remove("id"))
            .and_then(|value| value.as_str().map(str::to_owned))
            .filter(|id| valid_id(id))
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::InvalidData,
                    "Set a non-empty id on each [[model_providers]] entry.",
                )
            })?;
        validate_provider_models(&row)?;
        if indexed.insert(id.clone(), row).is_some() {
            return Err(Error::new(
                ErrorKind::InvalidData,
                format!("Duplicate provider id {id:?}."),
            ));
        }
    }
    *providers = toml::Value::Table(indexed);
    Ok(())
}

fn validate_provider_models(provider: &toml::Value) -> std::io::Result<()> {
    let invalid = |message| {
        Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            message,
        ))
    };
    if provider.get("model_settings").is_some() {
        return invalid(
            "Replace model_settings with [[model_providers.<id>.models]] and [model_providers.<id>.models.reasoning].",
        );
    }
    let Some(models) = provider.get("models") else {
        return Ok(());
    };
    let mut ids = std::collections::HashSet::new();
    let unique = models.as_array().is_some_and(|list| {
        list.iter().all(|entry| {
            entry
                .get("id")
                .and_then(toml::Value::as_str)
                .is_some_and(|id| ids.insert(id))
        })
    });
    if !unique {
        return invalid("Use [[model_providers.<id>.models]] with a unique id on each model.");
    }
    Ok(())
}

/// Index a provider list from a packaged or managed source before resolving its paths.
pub fn index_provider_list(config: &mut TomlValue) -> io::Result<()> {
    if config
        .get("model_providers")
        .is_some_and(TomlValue::is_array)
    {
        index_provider_entries(config)?;
    }
    Ok(())
}

pub fn deserialize_providers<'de, D>(
    deserializer: D,
    is_reserved: impl Fn(&str) -> bool,
) -> Result<HashMap<String, ModelProviderInfo>, D::Error>
where
    D: Deserializer<'de>,
{
    struct Definitions;
    impl<'de> serde::de::Visitor<'de> for Definitions {
        type Value = HashMap<String, ModelProviderInfo>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a [model_providers.<id>] table for each provider")
        }

        // Deserialize fields directly so strict mode can identify unknown keys.
        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            HashMap::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }

        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut rows: A,
        ) -> Result<Self::Value, A::Error> {
            let mut providers = HashMap::new();
            while let Some(row) = rows.next_element::<ProviderEntry>()? {
                if !valid_id(&row.id) || providers.insert(row.id, row.provider).is_some() {
                    return Err(serde::de::Error::custom(
                        "Each provider must have a unique, nonempty id.",
                    ));
                }
            }
            Ok(providers)
        }
    }
    let mut model_providers = deserializer.deserialize_any(Definitions)?;
    for (id, provider) in &mut model_providers {
        if provider.name.is_empty() && !is_reserved(id) {
            provider.name.clone_from(id);
        }
    }
    Ok(model_providers)
}
