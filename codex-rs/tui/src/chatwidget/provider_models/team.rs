//! [ag] Browse provider catalogs and return a model choice to the team editor.

use super::*;
use codex_config::config_toml::delegation::TeamTarget;
use codex_settings::subagent::TeamRole;

pub(in crate::chatwidget) const TEAM_MODELS_VIEW_ID: &str = "team-models";
pub(in crate::chatwidget) const TEAM_REASONING_VIEW_ID: &str = "team-reasoning";
pub(in crate::chatwidget) const TEAM_ADVANCED_VIEW_ID: &str = "team-advanced-reasoning";

pub(super) const PROVIDER_SHARING_NOTE: &str =
    "The provider receives assigned tasks and any shared conversation history.";
pub(in crate::chatwidget) const EFFORT_GUIDANCE: &str =
    "Higher effort gives the model more time to reason and can slow its replies.";
pub(in crate::chatwidget) const EFFORT_COLUMNS: (&str, &str, &str) =
    ("Level", "Best For", "Example");

type PickTarget = dyn Fn(TeamTarget, &AppEventSender) + Send + Sync;
type Cancel = dyn Fn(&AppEventSender) + Send + Sync;

#[derive(Clone)]
enum TeamPickerMode {
    ModelAndEffort,
    ModelOnly,
    EffortOnly(String),
}

#[derive(Clone)]
pub(in crate::chatwidget) struct TeamModelSelection {
    request_id: Uuid,
    role: TeamRole,
    mode: TeamPickerMode,
    current: Option<TeamTarget>,
    on_pick: Arc<PickTarget>,
    on_cancel: Arc<Cancel>,
}

impl TeamModelSelection {
    pub(super) fn guidance(&self, page: &ProviderPage) -> &'static str {
        match page {
            ProviderPage::Providers => "Team members can use different providers.",
            ProviderPage::Accounts(_) => match self.role {
                TeamRole::Coordinator => {
                    "The coordinator's account determines which models it can use and which usage limits apply."
                }
                TeamRole::Subagent => {
                    "The subagent's account determines which models it can use and which usage limits apply."
                }
            },
            ProviderPage::Models(_) => match self.role {
                TeamRole::Coordinator => {
                    "The coordinator uses this model to divide tasks and review subagent results."
                }
                TeamRole::Subagent => {
                    "The subagent uses this model to complete tasks from the coordinator."
                }
            },
        }
    }

    fn view_id(&self) -> &'static str {
        if self.edits_effort() {
            TEAM_REASONING_VIEW_ID
        } else {
            TEAM_MODELS_VIEW_ID
        }
    }

    pub(super) fn edits_effort(&self) -> bool {
        matches!(self.mode, TeamPickerMode::EffortOnly(_))
    }

    pub(super) fn accepts_model_directly(&self, provider: &str, model: &ModelPreset) -> bool {
        matches!(self.mode, TeamPickerMode::ModelOnly) || direct_effort(provider, model).is_some()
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

    pub(in crate::chatwidget) fn cancel_action(&self) -> SelectionAction {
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
        if matches!(self.mode, TeamPickerMode::ModelOnly) {
            let effort = if self.is_current_model(&provider, &model.model) {
                self.current_effort()
            } else if model.supported_reasoning_efforts.is_empty() && provider != OPENAI_PROVIDER_ID
            {
                None
            } else {
                Some(model.default_reasoning_effort)
            };
            vec![self.pick_action(provider, model.model, effort)]
        } else if let Some(effort) = direct_effort(&provider, &model) {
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

pub(super) fn describe_provider_row(
    item: &mut SelectionItem,
    page: &ProviderPage,
    target: &ProviderPage,
    providers: &Providers<'_>,
    choices: &Result<Vec<ModelPreset>, Unavailable>,
) {
    match page {
        ProviderPage::Providers => {
            let opens_accounts = matches!(target, ProviderPage::Accounts(_));
            let account_count = if opens_accounts {
                providers
                    .0
                    .iter()
                    .filter(|provider| target.includes(provider))
                    .count()
            } else {
                1
            };
            item.category_tag = Some(count_label(account_count, "account"));
            item.description = Some(
                if opens_accounts {
                    "Choose an account to view its models."
                } else {
                    "View available models."
                }
                .into(),
            );
        }
        ProviderPage::Accounts(_) => match choices {
            Ok(choices) => {
                item.category_tag = Some(count_label(choices.len(), "model"));
                item.description = Some(
                    choices
                        .iter()
                        .map(|model| model.display_name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
            Err(Unavailable::Empty) => {
                item.category_tag = Some(count_label(0, "model"));
            }
            Err(Unavailable::Loading | Unavailable::Failed(_)) => {}
        },
        ProviderPage::Models(_) => {}
    }
}

fn count_label(count: usize, noun: &str) -> String {
    let suffix = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{suffix}")
}

pub(super) fn model_columns(provider: &str, preset: &ModelPreset) -> (String, String) {
    let supported = &preset.supported_reasoning_efforts;
    let default = if supported.is_empty() && provider != OPENAI_PROVIDER_ID {
        "Provider default".into()
    } else {
        effort_label(&preset.default_reasoning_effort)
    };
    let levels = if supported.is_empty() {
        "Not advertised".into()
    } else {
        supported
            .iter()
            .map(|level| effort_label(&level.effort))
            .collect::<Vec<_>>()
            .join(", ")
    };
    (default, levels)
}

pub(in crate::chatwidget) fn effort_label(effort: &ReasoningEffortConfig) -> String {
    if effort == &ReasoningEffortConfig::XHigh {
        "Extra High".into()
    } else {
        ChatWidget::reasoning_effort_label(effort)
    }
}

pub(in crate::chatwidget) fn effort_example(
    effort: &ReasoningEffortConfig,
) -> Option<(&'static str, &'static str)> {
    match effort {
        ReasoningEffortConfig::Low => Some(("Simple tasks", "Find references to a function.")),
        ReasoningEffortConfig::Medium => Some(("Everyday work", "Implement a new feature.")),
        ReasoningEffortConfig::High => Some(("Complex tasks", "Diagnose a recurring bug.")),
        ReasoningEffortConfig::XHigh => {
            Some(("Difficult problems", "Investigate a race condition."))
        }
        _ => None,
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
        self.start_team_picker(
            role,
            current,
            TeamPickerMode::ModelAndEffort,
            on_pick,
            on_cancel,
        );
    }

    pub(crate) fn open_team_model_only_picker(
        &mut self,
        role: TeamRole,
        target: TeamTarget,
        on_pick: impl Fn(TeamTarget, &AppEventSender) + Send + Sync + 'static,
        on_cancel: impl Fn(&AppEventSender) + Send + Sync + 'static,
    ) {
        self.start_team_picker(
            role,
            Some(target),
            TeamPickerMode::ModelOnly,
            on_pick,
            on_cancel,
        );
    }

    pub(crate) fn open_team_effort_picker(
        &mut self,
        name: String,
        target: TeamTarget,
        on_pick: impl Fn(TeamTarget, &AppEventSender) + Send + Sync + 'static,
        on_cancel: impl Fn(&AppEventSender) + Send + Sync + 'static,
    ) {
        self.start_team_picker(
            TeamRole::Subagent,
            Some(target),
            TeamPickerMode::EffortOnly(name),
            on_pick,
            on_cancel,
        );
    }

    fn start_team_picker(
        &mut self,
        role: TeamRole,
        current: Option<TeamTarget>,
        mode: TeamPickerMode,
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
            mode,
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
            && self.fork.provider_picker.team.as_ref().is_some_and(|team| {
                self.bottom_pane
                    .selection_state_for_present_view(team.view_id())
                    .is_some()
            })
    }

    pub(super) fn show_team_model_picker_status(&mut self, message: &str) {
        let Some(team) = &self.fork.provider_picker.team else {
            return;
        };
        let view_id = team.view_id();
        let (title, subtitle) = match &team.mode {
            TeamPickerMode::EffortOnly(name) => (
                format!("{name} › Reasoning Effort"),
                Some("Codex is loading this model's reasoning levels.".to_owned()),
            ),
            TeamPickerMode::ModelAndEffort | TeamPickerMode::ModelOnly => {
                (message.to_owned(), None)
            }
        };
        let params = SelectionViewParams {
            view_id: Some(view_id),
            title: Some(title),
            subtitle,
            items: vec![SelectionItem::back()],
            on_cancel: Some(team.cancel_action()),
            fork_style: true,
            ..SelectionViewParams::picker()
        };
        if self
            .bottom_pane
            .selection_state_for_present_view(view_id)
            .is_some()
        {
            self.bottom_pane
                .replace_selection_view_if_present(view_id, params);
        } else {
            self.bottom_pane.show_selection_view(params);
        }
    }

    pub(super) fn refresh_team_effort_picker(&mut self) {
        let picker = &self.fork.provider_picker;
        let Some(team) = &picker.team else {
            return;
        };
        let (TeamPickerMode::EffortOnly(name), Some(target)) = (&team.mode, &team.current) else {
            return;
        };
        let result = if picker
            .team_labels
            .iter()
            .any(|entry| entry.id == target.provider)
        {
            match picker.team_models.get(&target.provider) {
                None => return,
                Some(Err(message)) => {
                    Err(format!("Codex could not load reasoning levels. {message}"))
                }
                Some(Ok(models)) => models
                    .iter()
                    .find(|preset| {
                        preset.model == target.model
                            && codex_settings::subagent::eligible_model(preset)
                    })
                    .ok_or_else(|| "This provider does not offer the subagent's model.".to_owned()),
            }
        } else {
            Err("The subagent's provider is unavailable.".to_owned())
        };
        let params = Self::team_effort_picker_params(name, target, team, result);
        self.bottom_pane
            .replace_selection_view_if_present(TEAM_REASONING_VIEW_ID, params);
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
            return Err(Unavailable::Empty);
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
