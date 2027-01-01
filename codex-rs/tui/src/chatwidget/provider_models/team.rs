//! [ag] Browse provider catalogs and return a model choice to the team editor.

use super::*;
use codex_config::config_toml::delegation::TeamTarget;
use codex_settings::subagent::TeamRole;

pub(in crate::chatwidget) const TEAM_MODELS_VIEW_ID: &str = "team-models";
pub(in crate::chatwidget) const TEAM_REASONING_VIEW_ID: &str = "team-reasoning";
pub(in crate::chatwidget) const TEAM_ADVANCED_VIEW_ID: &str = "team-advanced-reasoning";

type PickTarget = dyn Fn(TeamTarget, &AppEventSender) + Send + Sync;
type Cancel = dyn Fn(&AppEventSender) + Send + Sync;

#[derive(Clone)]
pub(in crate::chatwidget) struct TeamModelSelection {
    request_id: Uuid,
    role: TeamRole,
    current: Option<TeamTarget>,
    on_pick: Arc<PickTarget>,
    on_cancel: Arc<Cancel>,
}

impl TeamModelSelection {
    pub(super) fn guidance(&self, page: &ProviderPage) -> String {
        let role = self.role.label();
        match page {
            ProviderPage::Providers => {
                format!("Choose a provider for the {role}, or search across providers for a model.")
            }
            ProviderPage::Accounts(_) => {
                format!("Choose the account the {role} will use for requests.")
            }
            ProviderPage::Models(_) => match self.role {
                TeamRole::Coordinator => {
                    "Choose the model that assigns tasks and combines the results.".into()
                }
                TeamRole::Subagent => {
                    "Choose the model this subagent uses for assigned tasks.".into()
                }
            },
        }
    }

    pub(in crate::chatwidget) fn effort_guidance(&self) -> String {
        format!(
            "Higher effort gives the {} more time to reason through complex tasks.",
            self.role.label()
        )
    }

    pub(super) fn is_current_provider(&self, provider: &str) -> bool {
        self.current
            .as_ref()
            .is_some_and(|target| target.provider == provider)
    }

    pub(in crate::chatwidget) fn is_current_model(&self, provider: &str, model: &str) -> bool {
        self.current
            .as_ref()
            .is_some_and(|target| target.provider == provider && target.model == model)
    }

    pub(in crate::chatwidget) fn current_effort(&self) -> Option<ReasoningEffortConfig> {
        self.current
            .as_ref()
            .and_then(|target| target.reasoning_effort.clone())
    }

    pub(super) fn cancel_action(&self) -> SelectionAction {
        let cancel = self.on_cancel.clone();
        Box::new(move |tx| cancel(tx))
    }

    pub(in crate::chatwidget) fn pick_action(
        &self,
        provider: String,
        model: String,
        reasoning_effort: Option<ReasoningEffortConfig>,
    ) -> SelectionAction {
        let target = TeamTarget {
            provider,
            model,
            reasoning_effort,
        };
        let pick = self.on_pick.clone();
        Box::new(move |tx| pick(target.clone(), tx))
    }

    pub(super) fn model_actions(
        &self,
        parent: &'static str,
        provider: String,
        model: ModelPreset,
    ) -> Vec<SelectionAction> {
        if let Some(effort) = direct_effort(&provider, &model) {
            vec![self.pick_action(provider, model.model, effort)]
        } else {
            vec![self.reasoning_action(parent, provider, model, false)]
        }
    }

    pub(in crate::chatwidget) fn reasoning_action(
        &self,
        parent: &'static str,
        provider: String,
        model: ModelPreset,
        advanced: bool,
    ) -> SelectionAction {
        let request_id = self.request_id;
        Box::new(move |tx| {
            tx.send(AppEvent::TeamModelReasoning {
                request_id,
                parent,
                provider: provider.clone(),
                model: model.clone(),
                advanced,
            })
        })
    }
}

pub(super) fn direct_effort(
    provider: &str,
    preset: &ModelPreset,
) -> Option<Option<ReasoningEffortConfig>> {
    match preset.supported_reasoning_efforts.as_slice() {
        [] if provider != OPENAI_PROVIDER_ID => Some(None),
        [] if !ChatWidget::is_advanced_reasoning_effort(&preset.default_reasoning_effort) => {
            Some(Some(preset.default_reasoning_effort.clone()))
        }
        [one]
            if provider == OPENAI_PROVIDER_ID
                && !ChatWidget::is_advanced_reasoning_effort(&one.effort) =>
        {
            Some(Some(one.effort.clone()))
        }
        _ => None,
    }
}

impl ProviderPicker {
    pub(super) fn team_catalog_is_ready(&self) -> bool {
        if self.team_models.is_empty() {
            return false;
        }
        self.team
            .as_ref()
            .and_then(|team| team.current.as_ref())
            .is_none_or(|target| {
                !self
                    .team_labels
                    .iter()
                    .any(|provider| provider.id == target.provider)
                    || self.team_models.contains_key(&target.provider)
            })
    }
}

impl ChatWidget {
    pub(crate) fn team_model_catalog(&self, provider: &str) -> Option<&[ModelPreset]> {
        self.fork
            .provider_picker
            .team_models
            .get(provider)?
            .as_ref()
            .ok()
            .map(Vec::as_slice)
    }

    pub(crate) fn open_team_model_picker(
        &mut self,
        role: TeamRole,
        current: Option<TeamTarget>,
        on_pick: impl Fn(TeamTarget, &AppEventSender) + Send + Sync + 'static,
        on_cancel: impl Fn(&AppEventSender) + Send + Sync + 'static,
    ) {
        let request_id = Uuid::new_v4();
        let picker = &mut self.fork.provider_picker;
        picker.reset();
        picker.request = Some(request_id);
        picker.team = Some(TeamModelSelection {
            request_id,
            role,
            current,
            on_pick: Arc::new(on_pick),
            on_cancel: Arc::new(on_cancel),
        });
        self.show_team_model_picker_status("Loading Models…");
        self.app_event_tx
            .send(AppEvent::FetchTeamModelProviders { request_id });
    }

    pub(crate) fn team_model_picker_is_current(&self, request_id: Uuid) -> bool {
        self.fork.provider_picker.request == Some(request_id)
            && self.fork.provider_picker.team.is_some()
            && self
                .bottom_pane
                .selection_state_for_present_view(TEAM_MODELS_VIEW_ID)
                .is_some()
    }

    pub(super) fn show_team_model_picker_status(&mut self, message: &str) {
        let Some(team) = &self.fork.provider_picker.team else {
            return;
        };
        let params = SelectionViewParams {
            view_id: Some(TEAM_MODELS_VIEW_ID),
            title: Some(message.to_owned()),
            items: vec![SelectionItem::back()],
            on_cancel: Some(team.cancel_action()),
            ..SelectionViewParams::picker()
        };
        if self
            .bottom_pane
            .selection_state_for_present_view(TEAM_MODELS_VIEW_ID)
            .is_some()
        {
            self.bottom_pane
                .replace_selection_view_if_present(TEAM_MODELS_VIEW_ID, params);
        } else {
            self.bottom_pane.show_selection_view(params);
        }
    }

    pub(super) fn team_model_choices(
        &self,
        provider: &PickerProvider,
    ) -> Result<Vec<ModelPreset>, Unavailable> {
        let picker = &self.fork.provider_picker;
        let models = match picker.team_models.get(&provider.id) {
            Some(Err(message)) => return Err(Unavailable::Failed(message.clone())),
            None => return Err(Unavailable::Loading),
            Some(Ok(models)) => models,
        };
        let choices = models
            .iter()
            .filter(|preset| codex_settings::subagent::eligible_model(preset))
            .cloned()
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return Err(Unavailable::Failed(
                "No models are available for Delegation.".into(),
            ));
        }
        Ok(choices)
    }

    pub(crate) fn open_team_model_reasoning(
        &mut self,
        request_id: Uuid,
        parent: &'static str,
        provider: String,
        model: ModelPreset,
        advanced: bool,
    ) {
        if !self.team_model_picker_is_current(request_id)
            || self.bottom_pane.active_view_id() != Some(parent)
        {
            return;
        }
        let team = self.fork.provider_picker.team.clone();
        if advanced {
            self.open_advanced_reasoning_picker(model, Some(provider), team.as_ref());
        } else {
            self.open_reasoning_picker(model, Some(provider), team.as_ref());
        }
    }
}
