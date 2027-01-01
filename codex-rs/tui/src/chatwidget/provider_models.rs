//! [ag] Keep picker rows distinct when several credentials expose the same model.

use super::model_popups::MODEL_LOADING_VIEW_ID;
use super::model_popups::MODEL_SELECTION_VIEW_ID;
use super::*;
use crate::app_event::PickerProvider;
use crate::app_event::ProviderPage;
use crate::bottom_pane::delegation_columns;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use codex_settings::picker::Destination;
use codex_settings::picker::Providers;
use std::collections::HashMap;
use uuid::Uuid;

mod settings; // [ag]
pub(super) mod team; // [ag] Select models for a draft team.

use team::TEAM_MODELS_VIEW_ID;
use team::TeamModelSelection;

pub(super) const ACCOUNT_VIEW_ID: &str = "model-accounts";
pub(super) const PROVIDER_MODELS_VIEW_ID: &str = "provider-models";

enum Unavailable {
    Loading,
    Empty,
    Failed(String),
}

impl Unavailable {
    fn row(&self, label: &str) -> SelectionItem {
        match self {
            Self::Loading => SelectionItem {
                name: format!("{label} (loading...)"),
                is_disabled: true,
                ..Default::default()
            },
            Self::Empty => SelectionItem {
                name: label.to_owned(),
                disabled_reason: Some("No models are available for Delegation.".into()),
                ..Default::default()
            },
            Self::Failed(reason) => SelectionItem {
                name: label.to_owned(),
                disabled_reason: Some(reason.clone()),
                ..Default::default()
            },
        }
    }
}

// Keep both lists because a live discovery reply can change the index of a search result.
struct PickerPage {
    page: ProviderPage,
    rows: Vec<String>,
    search: Vec<String>,
}

impl PickerPage {
    fn keys(&self, searching: bool) -> &[String] {
        if searching && !self.search.is_empty() {
            &self.search
        } else {
            &self.rows
        }
    }
}

#[derive(Default)]
pub(super) struct ProviderPicker {
    request: Option<Uuid>,
    destination: Option<Destination>,
    settings_models: HashMap<String, Vec<ModelPreset>>,
    labels: Vec<PickerProvider>,
    pages: HashMap<&'static str, PickerPage>,
    last_models: HashMap<String, String>,
    // Pending providers do not participate in selection until their own request completes.
    results: HashMap<String, Result<(), String>>,
    team: Option<TeamModelSelection>,
    team_labels: Vec<PickerProvider>,
    team_models: HashMap<String, Result<Vec<ModelPreset>, String>>,
}

impl ProviderPicker {
    pub(super) fn reset(&mut self) {
        self.request = None;
        self.destination = None;
        self.settings_models.clear();
        self.results.clear();
        self.pages.clear();
        self.team = None;
        self.team_labels.clear();
        self.team_models.clear();
    }

    pub(super) fn waiting_for_providers(&self) -> bool {
        self.request.is_some() && self.team.is_none() && self.labels.is_empty()
    }

    pub(super) fn has_providers(&self) -> bool {
        self.request.is_some() && self.team.is_none() && !self.labels.is_empty()
    }

    fn providers(&self) -> Providers<'_> {
        if self.team.is_some() {
            Providers(&self.team_labels)
        } else {
            Providers(&self.labels)
        }
    }
}

impl ChatWidget {
    pub(super) fn start_provider_picker(&mut self, request_id: Uuid) {
        self.fork.provider_picker.reset();
        self.fork.provider_picker.labels.clear();
        if self.thread_params_mode != crate::ThreadParamsMode::Cloud
            && (self.can_replace_missing_provider() || self.model_catalog.provider().is_some())
            && !self.restrict_model_picker_to_luna_reserve()
        {
            let model = self.selected_model();
            self.fork
                .provider_picker
                .last_models
                .insert(self.config.model_provider_id.clone(), model);
            self.fork.provider_picker.request = Some(request_id);
        }
    }

    pub(crate) fn picker_provider(&self, request_id: Uuid) -> Option<&str> {
        if self.fork.provider_picker.request != Some(request_id)
            || self.fork.provider_picker.team.is_some()
            || self.model_catalog.provider_may_have_changed()
        {
            return None;
        }
        if self.fork.provider_picker.destination.is_some() {
            return Some(&self.config.model_provider_id);
        }
        self.missing_provider()
            .or_else(|| self.model_catalog.provider())
    }

    pub(crate) fn on_picker_providers(
        &mut self,
        request_id: Uuid,
        mut providers: Vec<PickerProvider>,
    ) {
        let team = self.team_model_picker_is_current(request_id);
        if !team && self.picker_provider(request_id).is_none() {
            return;
        }
        if team && providers.is_empty() {
            self.show_team_model_picker_status("No accounts are available for Delegation.");
            return;
        }
        if !team
            && self.fork.provider_picker.destination.is_none()
            && self.can_replace_missing_provider()
        {
            self.model_popup_request_id = None;
        }
        if providers.is_empty() && self.fork.provider_picker.destination.is_some() {
            self.fork.provider_picker.reset();
            if self
                .bottom_pane
                .dismiss_active_view_if_id(MODEL_LOADING_VIEW_ID)
            {
                self.add_error_message(
                    "Could not list providers. Check the server connection and provider settings."
                        .into(),
                );
            }
            return;
        }
        if providers.is_empty() {
            self.fork.provider_picker.reset();
            if self.model_popup_request_id.is_none()
                && self
                    .bottom_pane
                    .dismiss_active_view_if_id(MODEL_LOADING_VIEW_ID)
            {
                let message = if self.can_replace_missing_provider() {
                    "Could not load replacement providers. Press M to retry."
                } else {
                    "Could not load models. Try /model again."
                };
                self.add_error_message(message.into());
                self.on_modal_or_popup_closed();
            }
            return;
        }
        if self.has_chatgpt_account()
            && let Some(entry) = providers
                .iter_mut()
                .find(|entry| entry.id == OPENAI_PROVIDER_ID)
        {
            entry.name = "ChatGPT".to_string();
        }
        providers.sort_by_key(|entry| entry.id != OPENAI_PROVIDER_ID);
        if team {
            self.fork.provider_picker.team_labels = providers;
            self.refresh_provider_picker();
        } else {
            self.fork.provider_picker.labels = providers;
            self.refresh_provider_picker();
            self.refresh_status_line();
        }
    }

    pub(crate) fn on_picker_models(
        &mut self,
        request_id: Uuid,
        provider: String,
        result: Result<Vec<ModelPreset>, String>,
    ) {
        let team = self.team_model_picker_is_current(request_id);
        if (!team && self.picker_provider(request_id).is_none())
            || !self
                .fork
                .provider_picker
                .providers()
                .0
                .iter()
                .any(|entry| entry.id == provider)
        {
            return;
        }
        if team {
            self.fork
                .provider_picker
                .team_models
                .insert(provider, result);
        } else {
            let status = result.map(|models| {
                if self.fork.provider_picker.destination.is_some() {
                    self.fork
                        .provider_picker
                        .settings_models
                        .insert(provider.clone(), models);
                } else {
                    self.model_catalog
                        .catalogs
                        .insert(Some(provider.clone()), models, None);
                }
            });
            self.fork.provider_picker.results.insert(provider, status);
        }
        self.refresh_provider_picker();
    }

    pub(super) fn record_picker_result(
        &mut self,
        request_id: Uuid,
        result: &Result<Vec<ModelPreset>, String>,
    ) {
        if let Some(active) = self.picker_provider(request_id).map(str::to_owned) {
            let status = match result {
                Ok(models) if models.iter().any(|m| m.show_in_picker) => Ok(()),
                Ok(_) => Err("No models available.".into()),
                Err(_) => Err("Check this provider’s credentials and model list.".into()),
            };
            self.fork.provider_picker.results.insert(active, status);
        }
    }

    pub(super) fn picker_default_effort(
        &self,
        provider: Option<&str>,
        preset: &ModelPreset,
        choices: &[ReasoningEffortConfig],
        team: bool,
    ) -> Option<ReasoningEffortConfig> {
        let id = provider.unwrap_or(&self.config.model_provider_id);
        let mode = if team {
            ModeKind::Default
        } else {
            self.active_mode_kind()
        };
        let configured = self
            .local_settings
            .provider_reasoning
            .effort(id, &preset.model, mode);
        let plan = (mode == ModeKind::Plan && provider.is_some())
            .then_some(self.config.plan_mode_reasoning_effort.as_ref())
            .flatten();
        codex_settings::picker::default_effort(
            choices,
            configured,
            plan,
            &preset.default_reasoning_effort,
        )
    }

    pub(super) fn model_details(preset: &ModelPreset) -> String {
        let levels = preset
            .supported_reasoning_efforts
            .iter()
            .map(|level| Self::reasoning_effort_label(&level.effort))
            .collect::<Vec<_>>()
            .join(", ");
        let levels = if levels.is_empty() {
            "Not advertised"
        } else {
            &levels
        };
        let summaries = if preset.supports_reasoning_summary {
            "Supported"
        } else {
            "Not advertised"
        };
        format!("Reasoning levels: {levels} · Reasoning summaries: {summaries}")
    }

    pub(super) fn refresh_provider_picker(&mut self) {
        if self.fork.provider_picker.team.is_some() {
            if self.fork.provider_picker.team_catalog_is_ready()
                && self
                    .bottom_pane
                    .selection_state_for_present_view(TEAM_MODELS_VIEW_ID)
                    .is_some()
            {
                self.refresh_provider_pages(TEAM_MODELS_VIEW_ID);
            }
            return;
        }
        if !self.fork.provider_picker.has_providers()
            || self.restrict_model_picker_to_luna_reserve()
        {
            return;
        }
        let loading = self
            .bottom_pane
            .dismiss_active_view_if_id(MODEL_LOADING_VIEW_ID);
        if !loading
            && self
                .bottom_pane
                .selection_state_for_present_view(MODEL_SELECTION_VIEW_ID)
                .is_none()
        {
            return;
        }
        self.refresh_provider_pages(MODEL_SELECTION_VIEW_ID);
    }

    fn refresh_provider_pages(&mut self, root_id: &'static str) {
        let root = self.fork.provider_picker.providers().root();
        self.show_provider_page(root_id, root);
        for view_id in [ACCOUNT_VIEW_ID, PROVIDER_MODELS_VIEW_ID] {
            if self
                .bottom_pane
                .selection_state_for_present_view(view_id)
                .is_some()
                && let Some(current) = self.fork.provider_picker.pages.get(view_id)
            {
                self.show_provider_page(view_id, current.page.clone());
            }
        }
    }

    pub(crate) fn open_provider_page(
        &mut self,
        request_id: Uuid,
        parent: &'static str,
        page: ProviderPage,
    ) {
        if !(self.team_model_picker_is_current(request_id)
            || self.picker_provider(request_id).is_some())
            || self.bottom_pane.active_view_id() != Some(parent)
        {
            return;
        }
        let view_id = match page {
            ProviderPage::Providers => return,
            ProviderPage::Accounts(_) => ACCOUNT_VIEW_ID,
            ProviderPage::Models(_) => PROVIDER_MODELS_VIEW_ID,
        };
        self.show_provider_page(view_id, page);
    }

    fn show_provider_page(&mut self, view_id: &'static str, page: ProviderPage) {
        let Some(request_id) = self.fork.provider_picker.request else {
            return;
        };
        let team = self.fork.provider_picker.team.as_ref();
        let root_id = if team.is_some() {
            TEAM_MODELS_VIEW_ID
        } else {
            MODEL_SELECTION_VIEW_ID
        };
        let mut items = Vec::new();
        let mut search_items = Vec::new();
        let mut keys = PickerPage {
            page: page.clone(),
            rows: Vec::new(),
            search: Vec::new(),
        };
        let mut title = match (&page, team.is_some()) {
            (ProviderPage::Providers, true) => "Select Provider".to_owned(),
            (ProviderPage::Providers, false) => "Select provider".to_owned(),
            (ProviderPage::Accounts(group), true) => format!("{group} › Select Account"),
            (ProviderPage::Accounts(group), false) => format!("{group} › Select account"),
            (ProviderPage::Models(_), true) => "Select Model".to_owned(),
            (ProviderPage::Models(_), false) => "Select model".to_owned(),
        };
        self.add_settings_defaults(view_id, &page, &mut keys.rows, &mut items);
        let providers = self.fork.provider_picker.providers();
        for provider in providers.0 {
            if !page.includes(provider) {
                continue;
            }
            let active = team.map_or_else(
                || {
                    !self.can_replace_missing_provider()
                        && self.model_catalog.provider() == Some(provider.id.as_str())
                },
                |team| team.is_current_provider(&provider.id),
            );
            let label = providers.display_name(provider);
            let choices = self.provider_choices(provider, active);
            let active = self.settings_current(&provider.id, None).unwrap_or(active);
            if matches!(page, ProviderPage::Models(_)) {
                if view_id != root_id {
                    title = format!("{label} › {title}");
                }
                self.add_model_rows(
                    provider,
                    active,
                    choices,
                    (view_id, (view_id == root_id).then_some(label.as_str())),
                    &mut keys.rows,
                    &mut items,
                );
                self.add_custom_model(&provider.id, &mut keys.rows, &mut items);
                continue;
            }
            let (row_name, target) = providers.destination(&page, provider, &label);
            let (row_id, unavailable) = match &target {
                ProviderPage::Accounts(group) => (format!("group\0{group}"), None),
                _ => (provider.id.clone(), choices.as_ref().err()),
            };
            if let Some(index) = keys.rows.iter().position(|id| id == &row_id) {
                items[index].is_current |= active;
            } else {
                keys.rows.push(row_id);
                let mut item = unavailable.map_or_else(
                    || SelectionItem {
                        name: format!("{row_name} ›"),
                        description: self.preference_summary(&target),
                        ..Default::default()
                    },
                    |issue| issue.row(&row_name),
                );
                item.is_current = active;
                if team.is_some() {
                    team::describe_provider_row(&mut item, &page, &target, &providers, &choices);
                }
                if unavailable.is_none() {
                    let scoped = self.scope_model_picker_event();
                    item.actions.push(Box::new(move |tx| {
                        tx.send(scoped(AppEvent::OpenProviderPage {
                            request_id,
                            parent: view_id,
                            page: target.clone(),
                        }))
                    }));
                    item.dismiss_parent_on_child_accept = true;
                }
                items.push(item);
            }
            self.add_model_rows(
                provider,
                active,
                choices,
                (view_id, Some(&label)),
                &mut keys.search,
                &mut search_items,
            );
        }
        let header = if let Some(team) = team {
            let header = vec![
                Line::from(title.bold()),
                Line::from(team.guidance(&page).dim()),
            ];
            self.model_picker_header(header, /*team*/ true)
        } else if let Some(destination) = &self.fork.provider_picker.destination {
            self.settings_header(destination, &title)
        } else if let Some(provider) = self.missing_provider() {
            let heading = if view_id == MODEL_SELECTION_VIEW_ID {
                "Choose a replacement model"
            } else {
                &title
            };
            self.model_menu_header(heading,
                &format!("Codex cannot find provider “{provider}”. The selected provider will receive this chat’s history."))
        } else {
            self.model_menu_header(
                &title,
                if self.switching_active_model() {
                    "The selected provider receives this chat’s history immediately."
                } else {
                    "The selected provider receives this chat’s history on the next turn."
                },
            )
        };
        let on_cancel = team.and_then(|team| {
            keys.rows.push(String::new());
            items.push(SelectionItem::back());
            if !search_items.is_empty() {
                keys.search.push(String::new());
                search_items.push(SelectionItem::back());
            }
            (view_id == root_id).then(|| team.cancel_action())
        });
        let previous = self.fork.provider_picker.pages.get(view_id);
        let state = self.bottom_pane.selection_state_for_present_view(view_id);
        let (index, searching) = state.unwrap_or((None, false));
        let selected = index.and_then(|i| previous?.keys(searching).get(i));
        let initial_selected_idx = keys
            .keys(searching)
            .iter()
            .position(|key| Some(key) == selected)
            .or_else(|| {
                items
                    .iter()
                    .position(|item| item.is_current)
                    .filter(|_| !searching)
            })
            .or_else(|| {
                let ProviderPage::Models(provider) = &page else {
                    return None;
                };
                if searching {
                    return None;
                }
                let previous = team
                    .is_none()
                    .then(|| self.fork.provider_picker.last_models.get(provider))
                    .flatten();
                let preferred = self
                    .local_settings
                    .provider_reasoning
                    .model_picker
                    .get(provider)
                    .map(|p| &p.model);
                [previous, preferred]
                    .into_iter()
                    .flatten()
                    .find_map(|model| {
                        let key = format!("{provider}\0{model}");
                        keys.rows.iter().position(|id| id == &key)
                    })
            });
        self.fork.provider_picker.pages.insert(view_id, keys);
        let params = SelectionViewParams {
            view_id: Some(view_id),
            header,
            items,
            search_items,
            initial_selected_idx,
            is_searchable: true,
            auto_number_shortcuts: false,
            search_placeholder: Some(
                match &page {
                    ProviderPage::Providers => "Search providers, accounts and models",
                    ProviderPage::Accounts(_) => "Search accounts and models",
                    ProviderPage::Models(_) => "Search models",
                }
                .into(),
            ),
            on_cancel,
            footer_note: (team.is_some() && matches!(page, ProviderPage::Providers))
                .then(|| Line::from(team::PROVIDER_NOTE)),
            ..SelectionViewParams::picker()
        };
        let params = if team.is_some() {
            let columns = matches!(page, ProviderPage::Models(_))
                .then_some(codex_settings::subagent::MODEL_COLUMNS);
            delegation_columns(params, columns)
        } else {
            params
        };
        if state.is_some() {
            self.bottom_pane
                .replace_selection_view_if_present(view_id, params);
        } else {
            self.bottom_pane.show_selection_view(params);
        }
    }

    fn provider_choices(
        &self,
        provider: &PickerProvider,
        active: bool,
    ) -> Result<Vec<ModelPreset>, Unavailable> {
        if self.fork.provider_picker.team.is_some() {
            return self.team_model_choices(provider);
        }
        if let Some(destination) = &self.fork.provider_picker.destination {
            let picker = &self.fork.provider_picker;
            if let Some(Err(message)) = picker.results.get(&provider.id) {
                return Err(Unavailable::Failed(message.clone()));
            }
            let models = picker
                .settings_models
                .get(&provider.id)
                .ok_or(Unavailable::Loading)?;
            let choices = models
                .iter()
                .filter(|model| model.show_in_picker)
                .cloned()
                .collect::<Vec<_>>();
            if choices.is_empty() && !matches!(destination, Destination::Feature(_)) {
                return Err(Unavailable::Failed(
                    "This account does not offer eligible models.".into(),
                ));
            }
            return Ok(choices);
        }
        // Keep the active thread's access restrictions when browsing another account.
        let listed = (!active).then(|| {
            self.model_catalog
                .catalogs
                .models(&Some(provider.id.clone()))
        });
        let models = listed
            .as_deref()
            .unwrap_or_else(|| self.model_catalog.models());
        match self.fork.provider_picker.results.get(&provider.id) {
            Some(Err(message)) => return Err(Unavailable::Failed(message.clone())),
            None if !active || models.is_empty() => return Err(Unavailable::Loading),
            _ => {}
        }
        let choices = models
            .iter()
            .filter(|preset| preset.show_in_picker)
            .filter_map(|preset| self.model_for_selection(preset.clone()))
            .collect::<Vec<_>>();
        if choices.is_empty() {
            return Err(Unavailable::Failed("No models available.".into()));
        }
        Ok(choices)
    }

    fn add_model_rows(
        &self,
        provider: &PickerProvider,
        active: bool,
        choices: Result<Vec<ModelPreset>, Unavailable>,
        view: (&'static str, Option<&str>),
        ids: &mut Vec<String>,
        items: &mut Vec<SelectionItem>,
    ) {
        let (view_id, label) = view;
        let provider_id = &provider.id;
        let team = self.fork.provider_picker.team.as_ref();
        let search = label.map_or_else(String::new, |name| {
            format!("{name} {} {provider_id} ", provider.name)
        });
        let choices = match choices {
            Ok(choices) => choices,
            Err(issue) => {
                ids.push(provider_id.clone());
                items.push(SelectionItem {
                    search_value: Some(search),
                    ..issue.row(label.unwrap_or(&provider.name))
                });
                return;
            }
        };
        let mut name_counts = HashMap::new();
        for preset in &choices {
            *name_counts.entry(preset.display_name.clone()).or_insert(0) += 1;
        }
        for preset in choices {
            ids.push(format!("{provider_id}\0{}", preset.model));
            let model_name = if name_counts[&preset.display_name] > 1 {
                format!("{} ({})", preset.display_name, preset.model)
            } else {
                preset.display_name.clone()
            };
            if let Some(destination) = &self.fork.provider_picker.destination {
                items.push(self.settings_model_row(
                    destination,
                    provider_id,
                    preset,
                    model_name,
                    label,
                    &search,
                ));
                continue;
            }
            let direct = if team.is_some() {
                team::direct_effort(provider_id, &preset).is_some()
            } else {
                match preset.supported_reasoning_efforts.as_slice() {
                    [] => !Self::is_advanced_reasoning_effort(&preset.default_reasoning_effort),
                    [one] => {
                        provider_id == OPENAI_PROVIDER_ID
                            && !Self::is_advanced_reasoning_effort(&one.effort)
                    }
                    _ => false,
                }
            };
            let scoped = self.scope_model_picker_event();
            let (category_tag, description) = if team.is_some() {
                let (default_effort, levels) = team::model_columns(provider_id, &preset);
                (Some(default_effort), Some(levels))
            } else {
                (
                    None,
                    (!preset.description.is_empty()).then(|| preset.description.clone()),
                )
            };
            let provider_id = provider_id.clone();
            let is_current = team.map_or_else(
                || active && preset.model == self.current_model(),
                |team| team.is_current_model(&provider_id, &preset.model),
            );
            let actions = if let Some(team) = team {
                team.model_actions(view_id, provider_id, preset.clone())
            } else {
                let chosen = preset.clone();
                vec![Box::new(move |tx: &AppEventSender| {
                    tx.send(scoped(AppEvent::ProviderReasoning {
                        provider: provider_id.clone(),
                        model: chosen.clone(),
                        advanced: false,
                    }))
                }) as SelectionAction]
            };
            items.push(SelectionItem {
                name: match label {
                    Some(label) => format!("{label} · {model_name}"),
                    None => model_name,
                },
                search_value: Some(format!(
                    "{search}{} {} {}",
                    preset.display_name, preset.model, preset.id
                )),
                category_tag,
                description,
                selected_note: team.is_none().then(|| Self::model_details(&preset)),
                is_current,
                actions,
                dismiss_on_select: direct,
                dismiss_parent_on_child_accept: !direct,
                ..Default::default()
            });
        }
    }

    pub(super) fn provider_display_name(&self) -> Option<&str> {
        let id = &self.config.model_provider_id;
        self.fork
            .provider_picker
            .labels
            .iter()
            .find(|entry| &entry.id == id)
            .map(|entry| entry.name.as_str())
            .or_else(|| {
                let info = self.config.model_providers.get(id)?;
                if id == OPENAI_PROVIDER_ID
                    && self.has_chatgpt_account()
                    && self
                        .config
                        .model_providers
                        .values()
                        .any(|provider| provider.env_key.is_some())
                {
                    Some("ChatGPT")
                } else if info.env_key.is_some() {
                    Some(info.name.as_str())
                } else {
                    None
                }
            })
    }

    pub(super) fn status_provider_name(&self) -> String {
        let id = &self.config.model_provider_id;
        if id == OPENAI_PROVIDER_ID && self.has_chatgpt_account() {
            return "ChatGPT".into();
        }
        self.provider_display_name()
            .or_else(|| {
                self.config
                    .model_providers
                    .get(id)
                    .map(|info| info.name.as_str())
            })
            .unwrap_or(id)
            .to_owned()
    }

    pub(super) fn provider_model_label(&self, model: &str) -> String {
        let provider = self.provider_display_name();
        let model = self.model_display_name_for(model);
        match provider {
            Some(provider) => format!("{provider} · {model}"),
            None => model.to_owned(),
        }
    }
}
