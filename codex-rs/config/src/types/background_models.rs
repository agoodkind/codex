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

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FeatureModels {
    pub chat_titles: Option<FeatureModel>,
    pub suggestions: Option<FeatureModel>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(untagged)]
pub enum FeatureModel {
    Inherit(InheritModel),
    Fixed(crate::config_toml::delegation::Target),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum InheritModel {
    Chat,
}

impl Tui {
    // An explicit chat selection overrides shared defaults left by older clients.
    fn resolve_feature<'a>(
        &'a self,
        selection: Option<&'a FeatureModel>,
        legacy: Option<&'a str>,
    ) -> (Option<&'a str>, Option<&'a str>) {
        match selection {
            Some(FeatureModel::Fixed(target)) => (Some(&target.provider), Some(&target.model)),
            Some(FeatureModel::Inherit(InheritModel::Chat)) => (None, None),
            None => (
                self.background.provider.as_deref(),
                legacy.or(self.background.model.as_deref()),
            ),
        }
    }

    pub fn suggestion_target(&self) -> (Option<&str>, Option<&str>) {
        self.resolve_feature(
            self.feature_models.suggestions.as_ref(),
            self.suggestions.model.as_deref(),
        )
    }

    pub fn title_target(&self) -> (Option<&str>, Option<&str>) {
        self.resolve_feature(
            self.feature_models.chat_titles.as_ref(),
            self.chat_titles.model.as_deref(),
        )
    }

    pub fn prompt_suggestions_enabled(&self) -> bool {
        self.suggestions.automatic.unwrap_or(true)
    }
}
