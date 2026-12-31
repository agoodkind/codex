//! [ag] Fork settings in `config.toml`, and the formats that earlier fork releases wrote.

use super::is_reserved_model_provider_id;
use codex_protocol::config_types::ModeKind;

#[cfg(test)]
mod git_co_author_tests; // [ag]
use codex_model_provider_info::ModelProviderInfo;
use codex_protocol::openai_models::ReasoningEffort;
pub(crate) use codex_provider_config::index_provider_entries;
pub(crate) use codex_provider_config::index_provider_list;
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
    codex_provider_config::deserialize_providers(deserializer, is_reserved_model_provider_id)
}
