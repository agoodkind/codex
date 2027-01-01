use super::*;

pub fn picker_providers(
    reasoning: &ProviderReasoning,
    effort_label: fn(&ReasoningEffort) -> String,
    choices: Result<Vec<(String, String)>, String>,
) -> Menu {
    let mut items = Vec::new();
    let mut missing = reasoning
        .model_picker
        .keys()
        .chain(reasoning.plan.keys())
        .collect::<std::collections::BTreeSet<_>>();
    let notice = match choices {
        Ok(providers) => {
            for (id, name) in providers {
                missing.remove(&id);
                let mut description = match reasoning.model_picker.get(&id) {
                    Some(pref) => match &pref.reasoning_effort {
                        Some(effort) => format!("{} · {}", pref.model, effort_label(effort)),
                        None => pref.model.clone(),
                    },
                    None => "Automatic".into(),
                };
                if let Some(plan) = reasoning.plan.get(&id) {
                    description.push_str(&format!(" · Plan {}", effort_label(plan)));
                }
                items.push(Choice {
                    description: Some(description),
                    dismiss_parent_on_child_accept: true,
                    ..row(
                        format!("{name} ({id})"),
                        Event::PickModel(ModelPicker, id),
                        false,
                        false,
                    )
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    for id in missing {
        items.push(row(
            format!("Clear preference for {id}"),
            Event::SaveModel(id.clone(), None, None),
            false,
            true,
        ));
    }
    let mut params = view(ModelPicker, items);
    params.subtitle = notice.or_else(|| {
        Some("Choose a model, then set the reasoning levels for normal chats and Plan mode.".into())
    });
    params
}

pub fn picker_models(
    reasoning: &ProviderReasoning,
    is_advanced: fn(&ReasoningEffort) -> bool,
    provider: String,
    models: Result<Vec<ModelPreset>, String>,
) -> Menu {
    let current = reasoning.model_picker.get(&provider);
    let mut items = vec![Choice {
        search_value: Some("Automatic".into()),
        ..row(
            "Automatic",
            Event::SaveModel(provider.clone(), None, None),
            current.is_none(),
            true,
        )
    }];
    let notice = match models {
        Ok(models) => {
            for preset in models.into_iter().filter(|model| model.show_in_picker) {
                let selected = current.is_some_and(|pref| pref.model == preset.model);
                let search_value = Some(format!("{} {}", preset.display_name, preset.model));
                let efforts = preset
                    .supported_reasoning_efforts
                    .into_iter()
                    .map(|level| level.effort)
                    .filter(|level| !is_advanced(level))
                    .collect::<Vec<_>>();
                let direct = efforts.is_empty();
                let description =
                    (preset.display_name != preset.model).then(|| preset.model.clone());
                let event = if direct {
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
                        provider: provider.clone(),
                        model: preset.model,
                        efforts,
                    }
                };
                items.push(Choice {
                    description,
                    search_value,
                    dismiss_parent_on_child_accept: !direct,
                    ..row(preset.display_name, event, selected, direct)
                });
            }
            None
        }
        Err(error) => Some(error),
    };
    let mut params = view(ModelPicker, items);
    params.view_id = "fork-preferred-model";
    params.title = format!("Preferred model for {provider}");
    params.is_searchable = true;
    params.subtitle = notice;
    params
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
