//! [ag] Keep picker rows distinct when several credentials expose the same model.

use super::model_popups::MODEL_LOADING_VIEW_ID;
use super::model_popups::MODEL_SELECTION_VIEW_ID;
use super::*;
use codex_model_provider_info::OPENAI_PROVIDER_ID;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ProviderPicker {
    request: Option<Uuid>,
    labels: Vec<(String, String)>,
    efforts: HashMap<(String, String), Option<ReasoningEffortConfig>>,
    // Pending providers do not participate in selection until their own request completes.
    results: HashMap<String, Result<(), String>>,
}

impl ProviderPicker {
    pub(super) fn previous_effort(
        &self,
        provider: &str,
        model: &str,
    ) -> Option<&Option<ReasoningEffortConfig>> {
        self.efforts.get(&(provider.to_owned(), model.to_owned()))
    }

    pub(super) fn reset(&mut self) {
        self.request = None;
        self.results.clear();
    }

    pub(super) fn waiting_for_providers(&self) -> bool {
        self.request.is_some() && self.labels.is_empty()
    }

    pub(super) fn has_providers(&self) -> bool {
        self.request.is_some() && !self.labels.is_empty()
    }
}

impl ChatWidget {
    pub(super) fn start_provider_picker(&mut self, request_id: Uuid) {
        self.provider_picker.reset();
        self.provider_picker.labels.clear();
        if self.thread_params_mode != crate::ThreadParamsMode::Cloud
            && (self.can_replace_missing_provider() || self.model_catalog.provider().is_some())
            && !self.restrict_model_picker_to_luna_reserve()
        {
            let (model, effort) = self.selected_model_and_effort();
            self.provider_picker
                .efforts
                .insert((self.config.model_provider_id.clone(), model), effort);
            self.provider_picker.request = Some(request_id);
        }
    }

    pub(crate) fn picker_provider(&self, request_id: Uuid) -> Option<&str> {
        if self.provider_picker.request != Some(request_id)
            || self.model_catalog.provider_may_have_changed()
        {
            return None;
        }
        self.missing_provider()
            .or_else(|| self.model_catalog.provider())
    }

    pub(crate) fn on_picker_providers(
        &mut self,
        request_id: Uuid,
        mut providers: Vec<(String, String)>,
    ) {
        if self.picker_provider(request_id).is_none() {
            return;
        }
        if self.can_replace_missing_provider() {
            self.model_popup_request_id = None;
        }
        if providers.is_empty() {
            self.provider_picker.reset();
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
            && let Some((_, label)) = providers
                .iter_mut()
                .find(|(id, _)| id == OPENAI_PROVIDER_ID)
        {
            *label = "ChatGPT".to_string();
        }
        providers.sort_by_key(|(id, _)| id != OPENAI_PROVIDER_ID);
        self.provider_picker.labels = providers;
        self.refresh_provider_picker();
        self.refresh_status_line();
    }

    pub(crate) fn on_picker_models(
        &mut self,
        request_id: Uuid,
        provider: String,
        result: Result<Vec<ModelPreset>, String>,
    ) {
        if self.picker_provider(request_id).is_none()
            || !self
                .provider_picker
                .labels
                .iter()
                .any(|(id, _)| *id == provider)
        {
            return;
        }
        let status = result.map(|models| {
            Arc::make_mut(&mut self.model_catalog).set_provider_models(provider.clone(), models);
        });
        self.provider_picker.results.insert(provider, status);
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
            self.provider_picker.results.insert(active, status);
        }
    }

    pub(super) fn refresh_provider_picker(&mut self) {
        if !self.provider_picker.has_providers() || self.restrict_model_picker_to_luna_reserve() {
            return;
        }
        if self.bottom_pane.active_view_id() == Some(MODEL_LOADING_VIEW_ID) {
            self.bottom_pane.dismiss_view_by_id(MODEL_LOADING_VIEW_ID);
        } else if self.bottom_pane.active_view_id() != Some(MODEL_SELECTION_VIEW_ID)
            && self
                .bottom_pane
                .selected_index_for_present_view(MODEL_SELECTION_VIEW_ID)
                .is_none()
        {
            return;
        }
        let mut items = Vec::new();
        let mut ids = Vec::new();
        for (provider, label) in &self.provider_picker.labels {
            let label = if self
                .provider_picker
                .labels
                .iter()
                .any(|(id, name)| id != provider && name == label)
            {
                format!("{label} ({provider})")
            } else {
                label.clone()
            };
            let active = !self.can_replace_missing_provider()
                && Some(provider.as_str()) == self.model_catalog.provider();
            let models = self.model_catalog.models_for(&Some(provider.clone()));
            let mut choices = models
                .iter()
                .filter(|preset| preset.show_in_picker)
                .filter_map(|preset| self.model_for_selection(preset.clone()))
                .peekable();
            let error = match self.provider_picker.results.get(provider) {
                Some(Err(message)) => Some(message.clone()),
                None if !active || models.is_empty() => Some("Loading models…".into()),
                _ if choices.peek().is_none() => Some("No models available.".into()),
                _ => None,
            };
            if let Some(message) = error {
                ids.push(provider.clone());
                items.push(SelectionItem {
                    name: label.clone(),
                    search_value: Some(format!("{label} {provider}")),
                    disabled_reason: Some(message),
                    ..Default::default()
                });
                continue;
            }
            for preset in choices {
                ids.push(format!("{provider}\0{}", preset.model));
                let direct = match preset.supported_reasoning_efforts.as_slice() {
                    [] => !Self::is_advanced_reasoning_effort(&preset.default_reasoning_effort),
                    [one] => {
                        provider == OPENAI_PROVIDER_ID
                            && !Self::is_advanced_reasoning_effort(&one.effort)
                    }
                    _ => false,
                };
                let scoped = self.scope_model_picker_event();
                let provider_id = provider.clone();
                items.push(SelectionItem {
                    name: format!("{label} · {}", preset.display_name),
                    search_value: Some(format!(
                        "{label} {provider} {} {}",
                        preset.display_name, preset.model
                    )),
                    description: (!preset.description.is_empty())
                        .then(|| preset.description.clone()),
                    is_current: active && preset.model == self.current_model(),
                    actions: vec![Box::new(move |tx| {
                        tx.send(scoped(AppEvent::ProviderReasoning {
                            provider: provider_id.clone(),
                            model: preset.clone(),
                            advanced: false,
                        }));
                    })],
                    dismiss_on_select: direct,
                    dismiss_parent_on_child_accept: !direct,
                    ..Default::default()
                });
            }
        }
        self.show_model_selection_view(
            ids,
            SelectionViewParams {
                view_id: Some(MODEL_SELECTION_VIEW_ID),
                header: if let Some(provider) = self.missing_provider() {
                    self.model_menu_header(
                        "Choose a replacement model",
                        &format!("Codex cannot find provider “{provider}”. The selected provider will receive this chat’s history."),
                    )
                } else {
                    self.model_menu_header(
                        "Select Provider and Model",
                        "The selected provider receives this chat’s history on the next turn.",
                    )
                },
                items,
                is_searchable: true,
                auto_number_shortcuts: false,
                search_placeholder: Some("Search providers and models".into()),
                ..SelectionViewParams::picker()
            },
        );
    }

    pub(super) fn provider_model_label(&self, model: &str) -> String {
        let id = &self.config.model_provider_id;
        let provider = self
            .provider_picker
            .labels
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, label)| label.as_str())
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
            });
        let model = self.model_display_name_for(model);
        match provider {
            Some(provider) => format!("{provider} · {model}"),
            None => model.to_owned(),
        }
    }
}
