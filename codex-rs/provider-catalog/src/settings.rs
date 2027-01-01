use super::*;

pub fn models_from_ids(
    ids: impl IntoIterator<Item = String>,
    resolve: impl Fn(&str) -> ModelInfo,
) -> ModelsResponse {
    let models = ids
        .into_iter()
        .enumerate()
        .map(|(index, id)| {
            let mut model = resolve(&id);
            model.priority = i32::try_from(index).unwrap_or(i32::MAX);
            model.visibility = ModelVisibility::List;
            model.display_name.clone_from(&model.slug);
            // Public model IDs do not advertise the Codex configuration-update protocol.
            model.supports_reasoning_effort_updates = false;
            model.use_responses_lite = false;
            model.upgrade = None;
            model.availability_nux = None;
            model
        })
        .collect();
    ModelsResponse { models }
}

pub fn apply_model_settings(
    provider: &ModelProviderInfo,
    models: &mut Vec<ModelInfo>,
    resolve: impl Fn(&str) -> ModelInfo,
) {
    let Some(configured) = &provider.models else {
        return;
    };
    let mut existing: std::collections::HashSet<_> =
        models.iter().map(|model| model.slug.as_str()).collect();
    let missing = configured
        .iter()
        .filter(|model| existing.insert(&model.id))
        .map(|model| model.id.clone());
    let mut additions = models_from_ids(missing, resolve).models;
    let offset = models
        .iter()
        .map(|model| model.priority)
        .max()
        .unwrap_or(-1)
        .saturating_add(1);
    for model in &mut additions {
        model.priority = model.priority.saturating_add(offset);
    }
    models.extend(additions);
    for model in models {
        let Some(settings) = configured
            .iter()
            .find(|entry| entry.id == model.slug)
            .and_then(|entry| entry.reasoning.as_ref())
        else {
            continue;
        };
        model.supported_reasoning_levels = settings
            .reasoning_efforts
            .iter()
            .map(|effort| {
                model
                    .supported_reasoning_levels
                    .iter()
                    .find(|preset| &preset.effort == effort)
                    .cloned()
                    .unwrap_or_else(|| ReasoningEffortPreset {
                        effort: effort.clone(),
                        description: String::new(),
                    })
            })
            .collect();
        model
            .default_reasoning_level
            .clone_from(&settings.default_reasoning_effort);
        if let Some(summaries) = settings.supports_reasoning_summary {
            model.supports_reasoning_summary_parameter = summaries;
        }
    }
}

pub fn invalid_slug(slug: &str) -> bool {
    slug.trim().is_empty() || slug.chars().any(char::is_control)
}
