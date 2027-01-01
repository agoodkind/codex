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

pub fn visible_tools<T: Clone>(
    tools: std::sync::Arc<[T]>,
    has_top_level_instructions: bool,
    mut is_web_search: impl FnMut(&T) -> bool,
) -> std::sync::Arc<[T]> {
    if has_top_level_instructions {
        return tools;
    }

    // Hosted tools still require top-level Responses configuration.
    tools
        .iter()
        .filter(|tool| is_web_search(tool))
        .cloned()
        .collect()
}

pub struct OutputSchema<T> {
    pub schema: Option<T>,
    pub strict: bool,
}

impl<T: Clone> OutputSchema<T> {
    pub fn for_request(schema: Option<&T>, basic_guardian: bool) -> Self {
        Self {
            schema: schema.cloned(),
            strict: !basic_guardian,
        }
    }
}

/// A client and its model catalog belong to a single provider selection.
pub struct ProviderOwner<Client, Catalog> {
    pub client: Client,
    pub catalog: Catalog,
}

impl<Client, Catalog> ProviderOwner<Client, Catalog> {
    pub fn select(updated: Option<Self>, default: impl FnOnce() -> Self) -> Self {
        updated.unwrap_or_else(default)
    }
}

/// Resolve a coordinator's model pair without overriding a descendant's inherited selection.
pub fn coordinator_pair(
    source_has_parent: bool,
    mode: codex_protocol::config_types::ModeKind,
) -> Option<[u8; 16]> {
    if source_has_parent {
        return None;
    }
    mode.pair_key()
}
