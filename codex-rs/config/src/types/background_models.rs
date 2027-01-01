use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackgroundModels {
    pub provider: Option<String>,
    pub model: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PromptSuggestions {
    /// Suggest a next message automatically. Omit to enable.
    #[schemars(default = "default_true")]
    pub automatic: Option<bool>,
    #[serde(default)]
    pub accept_key: TuiPromptSuggestionKey,
    pub model: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChatTitles {
    pub model: Option<String>,
}

impl Tui {
    pub fn suggestion_model(&self) -> Option<&str> {
        self.suggestions
            .model
            .as_deref()
            .or(self.background.model.as_deref())
    }

    pub fn title_model(&self) -> Option<&str> {
        self.chat_titles
            .model
            .as_deref()
            .or(self.background.model.as_deref())
    }

    pub fn prompt_suggestions_enabled(&self) -> bool {
        self.suggestions.automatic.unwrap_or(true)
    }
}
