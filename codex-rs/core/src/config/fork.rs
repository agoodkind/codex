//! [ag] Apply user preferences when an open session reloads its configuration.

use super::Config;
use codex_config::config_toml::Compaction;
use codex_config::config_toml::ProviderReasoning;
use codex_config::config_toml::QuestionMode;
use codex_config::config_toml::SubagentModel;
use codex_config::config_toml::ToolsToml;
use serde::Deserialize;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct UserPreferences {
    #[serde(flatten)]
    provider_reasoning: Box<ProviderReasoning>,
    subagent_model: Option<SubagentModel>,
    compaction: Option<Compaction>,
    tools: Option<ToolsToml>,
}

impl UserPreferences {
    pub(super) fn apply(self, config: &mut Config) -> std::io::Result<()> {
        config.compact_keep_percent = Compaction::validated_keep_percent(self.compaction.as_ref())?;
        config.provider_reasoning = self.provider_reasoning;
        config.subagent_model = self.subagent_model;
        config.request_user_input_blocking_only = blocking_questions(self.tools.as_ref());
        config.experimental_request_user_input_enabled = self
            .tools
            .and_then(|tools| tools.experimental_request_user_input)
            .is_none_or(|questions| questions.enabled);
        Ok(())
    }
}

pub(super) fn blocking_questions(tools: Option<&ToolsToml>) -> bool {
    tools
        .and_then(|tools| tools.experimental_request_user_input.as_ref())
        .is_none_or(|questions| questions.mode == QuestionMode::Wait)
}
