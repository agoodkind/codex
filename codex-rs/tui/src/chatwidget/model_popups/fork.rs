use super::*;
use codex_config::config_toml::delegation::TeamTarget;

impl ChatWidget {
    pub(in crate::chatwidget) fn team_effort_picker_params(
        name: &str,
        target: &TeamTarget,
        team: &TeamModelSelection,
        model: Result<&ModelPreset, String>,
    ) -> SelectionViewParams {
        let mut params = SelectionViewParams {
            view_id: Some(TEAM_REASONING_VIEW_ID),
            title: Some(format!("{name} › Reasoning Effort")),
            on_cancel: Some(team.cancel_action()),
            fork_style: true,
            description_layout: SelectionDescriptionLayout::Columns,
            ..SelectionViewParams::picker()
        };
        let (subtitle, model) = match model {
            Ok(model) if !model.supported_reasoning_efforts.is_empty() => (
                "Higher effort gives this subagent more time to reason and can slow its replies."
                    .to_owned(),
                Some(model),
            ),
            Ok(_) => (
                "This model does not offer reasoning levels.".to_owned(),
                None,
            ),
            Err(message) => (message, None),
        };
        params.subtitle = Some(subtitle);
        if let Some(model) = model {
            params.items = model
                .supported_reasoning_efforts
                .iter()
                .map(|option| {
                    let effort = &option.effort;
                    let description = effort_description(effort).unwrap_or(&option.description);
                    SelectionItem {
                        name: team::effort_label(effort),
                        description: (!description.is_empty()).then(|| description.to_owned()),
                        is_current: target.reasoning_effort.as_ref() == Some(effort),
                        actions: vec![team.pick_action(
                            target.provider.clone(),
                            target.model.clone(),
                            Some(effort.clone()),
                        )],
                        dismiss_on_select: true,
                        ..Default::default()
                    }
                })
                .collect();
            params.initial_selected_idx = params
                .items
                .iter()
                .position(|item| item.is_current)
                .or_else(|| {
                    model
                        .supported_reasoning_efforts
                        .iter()
                        .position(|option| option.effort == model.default_reasoning_effort)
                });
        }
        params.items.push(SelectionItem::back());
        delegation_columns(params, None)
    }

    pub(in crate::chatwidget) fn offers_delegation_in_model_picker(&self) -> bool {
        self.fork.provider_picker.from_model_command
            && !self.active_side_conversation
            && self.collaboration_modes_enabled()
            && matches!(self.active_mode_kind(), ModeKind::Default | ModeKind::Plan)
    }

    pub(in crate::chatwidget) fn add_model_delegation_entry(
        &self,
        row_keys: &mut Vec<String>,
        items: &mut Vec<SelectionItem>,
    ) {
        if !self.offers_delegation_in_model_picker() {
            return;
        }
        row_keys.push(DELEGATION_MODEL_ROW_KEY.into());
        let scoped = self.scope_model_picker_event();
        let name = "Enter Delegation Mode";
        items.push(SelectionItem {
            group: 1,
            name: name.into(),
            search_value: Some(name.into()),
            actions: vec![Box::new(move |tx| {
                tx.send(scoped(AppEvent::ForkSetting(
                    codex_settings::subagent::event(
                        codex_settings::subagent::Action::PanelFromModel,
                    ),
                )));
            })],
            dismiss_on_select: true,
            ..Default::default()
        });
    }
}

fn effort_description(effort: &ReasoningEffortConfig) -> Option<&'static str> {
    match effort {
        ReasoningEffortConfig::Low => Some("For simple tasks with clear instructions."),
        ReasoningEffortConfig::Medium => Some("For everyday coding and review."),
        ReasoningEffortConfig::High => Some("For complex tasks with several steps."),
        ReasoningEffortConfig::XHigh => Some("For problems that need a closer look."),
        ReasoningEffortConfig::Max => Some("For extensive analysis."),
        ReasoningEffortConfig::Ultra => Some("For the most demanding tasks."),
        _ => None,
    }
}
