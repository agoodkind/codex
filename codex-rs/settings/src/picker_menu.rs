use super::*;

pub fn preference_event(
    reasoning: &ProviderReasoning,
    is_advanced: fn(&ReasoningEffort) -> bool,
    provider: String,
    preset: ModelPreset,
) -> Event {
    let efforts = preset
        .supported_reasoning_efforts
        .into_iter()
        .map(|level| level.effort)
        .filter(|level| !is_advanced(level))
        .collect::<Vec<_>>();
    if efforts.is_empty() {
        Event::SaveModel(
            provider.clone(),
            Some(ModelPickerPreference {
                model: preset.model,
                reasoning_effort: None,
            }),
            reasoning.plan.get(&provider).cloned(),
        )
    } else {
        Event::PickEffort {
            provider,
            model: preset.model,
            efforts,
        }
    }
}

pub fn picker_efforts(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    provider: String,
    model: String,
    efforts: Vec<ReasoningEffort>,
) -> Menu {
    let current = reasoning
        .model_picker
        .get(&provider)
        .filter(|pref| pref.model == model)
        .and_then(|pref| pref.reasoning_effort.as_ref());
    let items = std::iter::once(None)
        .chain(efforts.iter().cloned().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(effort_label)
                .unwrap_or_else(|| "Use catalog default".into());
            let selected = effort.as_ref() == current;
            Choice {
                dismiss_parent_on_child_accept: true,
                ..row(
                    label,
                    Event::PickPlanEffort {
                        provider: provider.clone(),
                        preference: ModelPickerPreference {
                            model: model.clone(),
                            reasoning_effort: effort,
                        },
                        efforts: efforts.clone(),
                    },
                    selected,
                    false,
                )
            }
        })
        .collect();
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-preferred-effort";
    params.title = format!("Default reasoning level for {model}");
    params
}

pub fn picker_plan_efforts(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    provider: String,
    preference: ModelPickerPreference,
    efforts: Vec<ReasoningEffort>,
) -> Menu {
    let current = reasoning.plan.get(&provider);
    let items = std::iter::once(None)
        .chain(efforts.into_iter().map(Some))
        .map(|effort| {
            let label = effort
                .as_ref()
                .map(effort_label)
                .unwrap_or_else(|| "Use global Plan mode default".into());
            let selected = effort.as_ref() == current;
            row(
                label,
                Event::SaveModel(provider.clone(), Some(preference.clone()), effort),
                selected,
                true,
            )
        })
        .collect();
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-plan-effort";
    params.title = format!("Plan mode reasoning level for {provider}");
    params
}
