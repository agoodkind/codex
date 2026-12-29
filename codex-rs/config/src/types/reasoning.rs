//! [ag] Configure the two places where Codex displays reasoning summaries.

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TuiReasoning {
    /// Choose when the full-screen chat expands a reasoning summary.
    #[serde(default)]
    pub inline: InlineReasoningMode,
    /// Choose what the row above the composer shows during reasoning.
    #[serde(default)]
    pub status: ReasoningStatusMode,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineReasoningMode {
    #[default]
    Collapsed,
    CollapseOnCompletion,
    LatestExpanded,
    Expanded,
    AlwaysExpanded,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, Default, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningStatusMode {
    #[default]
    Preview,
    Working,
    Hint,
    Hidden,
}
