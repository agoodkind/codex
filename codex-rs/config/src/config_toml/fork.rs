//! [ag] Fork settings in `config.toml`, and the formats that earlier fork releases wrote.

use super::is_reserved_model_provider_id;
use codex_protocol::config_types::ModeKind;

#[cfg(test)]
mod git_co_author_tests; // [ag]
use codex_model_provider_info::ModelProviderInfo;
use codex_protocol::openai_models::ReasoningEffort;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use toml::Value as TomlValue;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelPickerPreference {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProviderReasoning {
    pub model_picker: HashMap<String, ModelPickerPreference>,
    #[serde(rename = "plan_mode_reasoning_effort_by_provider")]
    pub plan: HashMap<String, ReasoningEffort>,
}

impl super::ConfigToml {
    pub fn take_provider_reasoning(&mut self) -> ProviderReasoning {
        ProviderReasoning {
            model_picker: std::mem::take(&mut self.model_picker),
            plan: std::mem::take(&mut self.plan_mode_reasoning_effort_by_provider),
        }
    }
}

impl ProviderReasoning {
    pub fn effort(&self, provider: &str, model: &str, mode: ModeKind) -> Option<&ReasoningEffort> {
        match mode {
            ModeKind::Plan => self.plan.get(provider),
            _ => self
                .model_picker
                .get(provider)
                .filter(|pref| pref.model == model)
                .and_then(|pref| pref.reasoning_effort.as_ref()),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubagentModel {
    pub provider: String,
    pub model: String,
    pub mode: SubagentModelMode,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubagentModelMode {
    Prefer,
    Default,
    Force,
}

// [ag] All three modes keep a question available until answered or dismissed.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum QuestionMode {
    #[default]
    Wait,
    Open,
    Shortcut,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Compaction {
    /// Keep up to this percentage of recent tokens verbatim. Zero requests ordinary compaction.
    #[serde(default)]
    #[schemars(range(min = 0, max = 99))]
    pub keep_recent_percent: u8,
}

impl Compaction {
    pub fn validated_keep_percent(settings: Option<&Self>) -> io::Result<u8> {
        let percent = settings.map_or(0, |settings| settings.keep_recent_percent);
        if !codex_compaction_policy::valid_percent(percent) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "compaction.keep_recent_percent must be between 0 and 99",
            ));
        }
        Ok(percent)
    }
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
pub(crate) fn index_provider_entries(config: &mut toml::Value) -> std::io::Result<()> {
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
            .filter(|id| !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control))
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
pub(crate) fn index_provider_list(config: &mut TomlValue) -> io::Result<()> {
    if config
        .get("model_providers")
        .is_some_and(TomlValue::is_array)
    {
        index_provider_entries(config)?;
    }
    Ok(())
}

/// Index the providers in a configuration file and reject settings that the fork removed.
pub(crate) fn normalize(mut config: TomlValue, path: &Path) -> io::Result<TomlValue> {
    index_provider_entries(&mut config)?;
    reject_removed_fork_settings(&config, path)?;
    Ok(config)
}

fn reject_removed_fork_settings(config: &TomlValue, path: &Path) -> io::Result<()> {
    let mut issues = Vec::new();
    let mut check = |table: &TomlValue, prefix: &str| {
        for &(old, new) in codex_protocol::config_types::REMOVED_FORK_SETTINGS {
            if old
                .split('.')
                .try_fold(table, |value, key| value.get(key))
                .is_some()
            {
                issues.push(format!("Replace {prefix}{old} with {prefix}{new}."));
            }
        }
    };
    check(config, "");
    if let Some(profiles) = config.get("profiles").and_then(TomlValue::as_table) {
        for (id, profile) in profiles {
            check(profile, &format!("profiles.{id}."));
        }
    }
    if issues.is_empty() {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {}", path.display(), issues.join(" ")),
    ))
}

pub(super) fn deserialize_providers<'de, D>(
    deserializer: D,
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
                if row.id.trim().is_empty()
                    || row.id.trim() != row.id
                    || row.id.chars().any(char::is_control)
                    || providers.insert(row.id, row.provider).is_some()
                {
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
        if provider.name.is_empty() && !is_reserved_model_provider_id(id) {
            provider.name.clone_from(id);
        }
    }
    Ok(model_providers)
}
