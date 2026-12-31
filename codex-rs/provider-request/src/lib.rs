//! [ag] Select provider request fields and attribute response usage to the selected model.

use codex_protocol::openai_models::ModelInfo;
use codex_protocol::openai_models::ReasoningEffort;
use codex_protocol::openai_models::ReasoningEffortPreset;
use codex_protocol::protocol::ModelTokenUsage;
use codex_protocol::protocol::TokenUsage;
use codex_protocol::protocol::TokenUsageInfo;

pub mod switching;

#[cfg(test)]
mod tests;

pub struct ReasoningLevels<'a> {
    pub supported: &'a [ReasoningEffortPreset],
    pub default: Option<&'a ReasoningEffort>,
}

impl<'a> From<&'a ModelInfo> for ReasoningLevels<'a> {
    fn from(model: &'a ModelInfo) -> Self {
        Self {
            supported: &model.supported_reasoning_levels,
            default: model.default_reasoning_level.as_ref(),
        }
    }
}

impl ReasoningLevels<'_> {
    pub fn supports(&self, selected: &ReasoningEffort) -> bool {
        self.supported.iter().any(|level| &level.effort == selected)
    }

    /// Only a fresh chat with an API key starts with the provider's default.
    pub fn for_new_api_key_chat(
        &self,
        selected: Option<ReasoningEffort>,
    ) -> Option<ReasoningEffort> {
        selected
            .filter(|effort| self.supports(effort))
            .or_else(|| self.default.cloned())
    }

    /// An API key request preserves an unset choice, even if the model has a default.
    pub fn for_request(
        &self,
        selected: Option<ReasoningEffort>,
        uses_env_key: bool,
    ) -> Option<ReasoningEffort> {
        if uses_env_key {
            selected.filter(|effort| self.supports(effort) || Some(effort) == self.default)
        } else {
            selected.or_else(|| self.default.cloned())
        }
    }
}

/// Evaluate the resolved effort because model catalogs can map one effort to another.
pub fn include_encrypted_reasoning(
    uses_env_key: bool,
    has_reasoning: bool,
    effort: Option<&ReasoningEffort>,
) -> bool {
    !uses_env_key || (has_reasoning && effort != Some(&ReasoningEffort::None))
}

pub fn include_client_metadata(uses_env_key: bool, include_internal: bool) -> bool {
    !uses_env_key || include_internal
}

/// Only a provider response with reported details starts a new per-model row.
pub fn response_usage(usage: &TokenUsage, provider: &str, model: &str) -> TokenUsage {
    let mut attributed = usage.clone();
    if usage.reported_details.is_some() {
        attributed.by_model = Some(vec![ModelTokenUsage::from_response(
            provider.to_owned(),
            model.to_owned(),
            usage,
        )]);
    }
    attributed
}

/// Temporary helpers inherit the context count but report only their own model usage.
pub fn fork_usage(mut info: TokenUsageInfo, ephemeral: bool) -> TokenUsageInfo {
    if ephemeral {
        info.total_token_usage.by_model = None;
    }
    info
}
