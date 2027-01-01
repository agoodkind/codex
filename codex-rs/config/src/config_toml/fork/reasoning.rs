use super::*;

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
