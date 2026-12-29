//! [ag] The fork adds model settings, account labels, and Git attribution.

use super::ModelProviderInfo;
use codex_protocol::openai_models::ReasoningEffort;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// A single Git identity for the commit instructions.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, JsonSchema)]
#[serde(try_from = "String")]
#[schemars(transparent)]
pub struct GitCoAuthor(String);

impl GitCoAuthor {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for GitCoAuthor {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        const INVALID: &str = "Set git_co_author to a single name and email like Gemini <gemini-code-assist@google.com>.";
        let (name, email) = value
            .strip_suffix('>')
            .and_then(|v| v.split_once(" <"))
            .ok_or(INVALID)?;
        let (local, domain) = email.split_once('@').ok_or(INVALID)?;
        if name.trim().is_empty()
            || name != name.trim()
            || name.contains(['<', '>'])
            || value.chars().any(char::is_control)
            || value.contains(['\u{2028}', '\u{2029}', '`'])
            || local.is_empty()
            || domain.is_empty()
            || domain.contains('@')
            || email.contains(['<', '>'])
            || email.contains(char::is_whitespace)
        {
            return Err(INVALID);
        }
        Ok(Self(value))
    }
}

/// One model available on this provider.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfiguredModel {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ModelReasoningSettings>,
}

/// Override reasoning capabilities for one exact model ID on this provider.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelReasoningSettings {
    /// List supported reasoning levels. Include "none" only if the model can disable reasoning.
    #[serde(rename = "levels")]
    pub reasoning_efforts: Vec<ReasoningEffort>,
    /// Select the initial level. Omit to let the provider choose.
    #[serde(rename = "default")]
    pub default_reasoning_effort: Option<ReasoningEffort>,
    /// Allow requesting reasoning summaries when the provider supports them.
    #[serde(rename = "supports_summary")]
    pub supports_reasoning_summary: Option<bool>,
}

impl ModelReasoningSettings {
    fn validate(&self, id: &str) -> Result<(), String> {
        let mut levels = std::collections::HashSet::new();
        if self.reasoning_efforts.iter().any(|level| {
            !levels.insert(level)
                || matches!(
                    level,
                    ReasoningEffort::Ultra
                        | ReasoningEffort::Persistent
                        | ReasoningEffort::Custom(_)
                )
        }) {
            return Err(format!(
                "models.{id}.reasoning.levels must contain unique OpenAI effort values."
            ));
        }
        if let Some(level) = &self.default_reasoning_effort
            && !levels.contains(level)
        {
            return Err(format!(
                "Include {level} in models.{id}.reasoning.levels or remove reasoning.default."
            ));
        }
        Ok(())
    }
}

impl ModelProviderInfo {
    pub fn only_overrides_git_co_author(&self) -> bool {
        self.git_co_author.is_some()
            && self
                == &Self {
                    git_co_author: self.git_co_author.clone(),
                    ..Default::default()
                }
    }

    /// Return the exports that authenticate requests to this provider.
    pub fn credential_variables(&self) -> impl Iterator<Item = &str> {
        let headers = self
            .env_http_headers
            .iter()
            .flatten()
            .filter_map(|(header, name)| {
                matches!(
                    header.to_ascii_lowercase().as_str(),
                    "authorization"
                        | "proxy-authorization"
                        | "cookie"
                        | "x-api-key"
                        | "api-key"
                        | "x-auth-token"
                )
                .then_some(name.as_str())
            });
        self.env_key.as_deref().into_iter().chain(headers)
    }

    /// Display labels for a single account in the Providers tab.
    pub fn account_group(&self) -> Option<(&str, &str)> {
        Some((
            self.group.as_deref()?.trim(),
            self.account.as_deref()?.trim(),
        ))
    }

    pub(super) fn validate_fork_fields(&self) -> Result<(), String> {
        match (&self.group, &self.account) {
            (None, None) => {}
            (Some(group), Some(account)) => {
                for (field, label) in [("group", group), ("account", account)] {
                    if label.trim().is_empty() || label.chars().any(char::is_control) {
                        return Err(format!("{field} must be a non-empty, single-line label"));
                    }
                }
            }
            _ => return Err("set both group and account on the same model provider".into()),
        }
        if self.discover_models == Some(false) && self.models.is_none() {
            return Err("Add at least one model ID or enable discover_models.".into());
        }
        if let Some(models) = &self.models {
            let mut ids = std::collections::HashSet::new();
            if models.is_empty()
                || models.iter().any(|model| {
                    let id = &model.id;
                    id.is_empty()
                        || id.trim() != id
                        || id.chars().any(char::is_control)
                        || !ids.insert(id)
                })
            {
                return Err("provider models must list unique, non-empty model IDs without surrounding whitespace or control characters".into());
            }
            for model in models {
                if let Some(reasoning) = &model.reasoning {
                    reasoning.validate(&model.id)?;
                }
            }
        }
        Ok(())
    }
}
