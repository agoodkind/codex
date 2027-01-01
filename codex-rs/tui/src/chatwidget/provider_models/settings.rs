//! [ag] Reuse the conversation picker without switching the active conversation.
use super::*;
use codex_config::config_toml::delegation::Target;
use codex_settings::Event;
use codex_settings::Page;

impl ChatWidget {
    pub(crate) fn open_settings_picker(
        &mut self,
        server: &crate::app_server_session::AppServerSession,
        destination: Destination,
    ) {
        if let Some(message) = self.model_picker_unavailable() {
            self.add_error_message(message);
            return;
        }
        if self.thread_params_mode == crate::ThreadParamsMode::Cloud
            || self.restrict_model_picker_to_luna_reserve()
        {
            self.add_error_message("This session does not support provider selection.".into());
            return;
        }
        let request_id = self.start_settings_picker(destination);
        server.discover_picker_models(request_id, None, self.app_event_tx.clone());
    }

    pub(in crate::chatwidget) fn start_settings_picker(
        &mut self,
        destination: Destination,
    ) -> Uuid {
        let request_id = Uuid::new_v4();
        let picker = &mut self.fork.provider_picker;
        picker.reset();
        picker.labels.clear();
        picker.destination = Some(destination);
        picker.request = Some(request_id);
        self.bottom_pane.show_selection_view(SelectionViewParams {
            view_id: Some(MODEL_LOADING_VIEW_ID),
            title: Some("Loading models…".into()),
            ..SelectionViewParams::picker()
        });
        request_id
    }

    pub(super) fn settings_header(
        &self,
        destination: &Destination,
        title: &str,
    ) -> Box<dyn Renderable> {
        let hint = match destination {
            Destination::Feature(Page::TitleModel) => {
                "This provider receives chat context for titles and /rename."
            }
            Destination::Feature(_) => {
                "This provider receives chat context for prompt suggestions."
            }
            Destination::Preferences => {
                "Choose a model to set normal and Plan mode reasoning levels."
            }
            Destination::Delegation(_, true) => "Choose the coordinator model for this pair.",
            Destination::Delegation(_, false) => "Choose the subagent model for this pair.",
        };
        self.model_menu_header(title, hint)
    }

    pub(super) fn settings_current(&self, provider: &str, model: Option<&str>) -> Option<bool> {
        let settings = &self.local_settings;
        let matches_target = |target: &Target| {
            target.provider == provider && model.is_none_or(|id| id == target.model)
        };
        Some(match self.fork.provider_picker.destination.as_ref()? {
            Destination::Feature(page) => {
                let (account, selected) = page.target(&settings.tui);
                account == Some(provider) && model.is_none_or(|id| selected == Some(id))
            }
            Destination::Preferences => settings
                .provider_reasoning
                .model_picker
                .get(provider)
                .is_some_and(|pref| model.is_none_or(|id| pref.model == id)),
            Destination::Delegation(draft, true) => matches_target(&draft.coordinator),
            Destination::Delegation(draft, false) => {
                draft.subagent.as_ref().is_some_and(matches_target)
            }
        })
    }

    pub(super) fn preference_summary(&self, page: &ProviderPage) -> Option<String> {
        let ProviderPage::Models(id) = page else {
            return None;
        };
        if !matches!(
            self.fork.provider_picker.destination,
            Some(Destination::Preferences)
        ) {
            return None;
        }
        let prefs = &self.local_settings.provider_reasoning;
        let mut summary = match prefs.model_picker.get(id) {
            Some(pref) => match &pref.reasoning_effort {
                Some(effort) => {
                    format!("{} · {}", pref.model, Self::reasoning_effort_label(effort))
                }
                None => pref.model.clone(),
            },
            None => "Automatic".into(),
        };
        if let Some(plan) = prefs.plan.get(id) {
            summary.push_str(&format!(" · Plan {}", Self::reasoning_effort_label(plan)));
        }
        Some(summary)
    }

    fn setting_action(&self, event: Event) -> SelectionItem {
        let scoped = self.scope_model_picker_event();
        let direct = !matches!(event, Event::PickEffort { .. });
        SelectionItem {
            actions: vec![Box::new(move |tx| {
                tx.send(scoped(AppEvent::ForkSetting(event.clone())))
            })],
            dismiss_on_select: direct,
            dismiss_parent_on_child_accept: !direct,
            ..Default::default()
        }
    }

    pub(super) fn add_settings_defaults(
        &self,
        view_id: &str,
        page: &ProviderPage,
        ids: &mut Vec<String>,
        items: &mut Vec<SelectionItem>,
    ) {
        match self.fork.provider_picker.destination.as_ref() {
            Some(Destination::Feature(feature)) if view_id == MODEL_SELECTION_VIEW_ID => {
                let (provider, model) = feature.target(&self.local_settings.tui);
                if let Some(provider) = provider
                    && !self
                        .fork
                        .provider_picker
                        .labels
                        .iter()
                        .any(|p| p.id == provider)
                {
                    ids.push(format!("missing\0{provider}"));
                    items.push(
                        Unavailable::Failed("Choose another account or use the chat model.".into())
                            .row(provider),
                    );
                }
                ids.push("feature\0default".into());
                items.push(SelectionItem {
                    name: "Use chat model".into(),
                    is_current: provider.is_none() && model.is_none(),
                    ..self.setting_action(Event::SetFeatureModel(*feature, None))
                });
            }
            Some(Destination::Preferences) => {
                let prefs = &self.local_settings.provider_reasoning;
                if view_id == MODEL_SELECTION_VIEW_ID {
                    let missing = prefs
                        .model_picker
                        .keys()
                        .chain(prefs.plan.keys())
                        .collect::<std::collections::BTreeSet<_>>();
                    for id in missing {
                        if !self.fork.provider_picker.labels.iter().any(|p| p.id == *id) {
                            ids.push(format!("clear\0{id}"));
                            items.push(SelectionItem {
                                name: format!("Clear preference for {id}"),
                                ..self.setting_action(Event::SaveModel(id.clone(), None, None))
                            });
                        }
                    }
                }
                if let ProviderPage::Models(id) = page {
                    ids.push("automatic".into());
                    items.push(SelectionItem {
                        name: "Automatic".into(),
                        search_value: Some("Automatic".into()),
                        is_current: !prefs.model_picker.contains_key(id),
                        ..self.setting_action(Event::SaveModel(id.clone(), None, None))
                    });
                }
            }
            _ => {}
        }
    }

    pub(super) fn add_custom_model(
        &self,
        provider: &str,
        ids: &mut Vec<String>,
        items: &mut Vec<SelectionItem>,
    ) {
        if let Some(Destination::Feature(page)) = &self.fork.provider_picker.destination
            && self
                .fork
                .provider_picker
                .settings_models
                .contains_key(provider)
        {
            ids.push("custom".into());
            items.push(SelectionItem {
                name: "Enter a model ID".into(),
                ..self.setting_action(Event::EnterModel(*page, provider.into()))
            });
        }
    }

    pub(super) fn settings_model_row(
        &self,
        destination: &Destination,
        provider: &str,
        preset: ModelPreset,
        name: String,
        label: Option<&str>,
        search: &str,
    ) -> SelectionItem {
        let target = Target {
            provider: provider.into(),
            model: preset.model.clone(),
        };
        let current = self
            .settings_current(provider, Some(&preset.model))
            .unwrap_or(false);
        let description = (!preset.description.is_empty()).then(|| preset.description.clone());
        let search_value = Some(format!(
            "{search}{} {} {}",
            preset.display_name, preset.model, preset.id
        ));
        let event = match destination {
            Destination::Feature(page) => Event::SetFeatureModel(*page, Some(target)),
            Destination::Preferences => codex_settings::preference_event(
                &self.local_settings.provider_reasoning,
                Self::is_advanced_reasoning_effort,
                provider.into(),
                preset,
            ),
            Destination::Delegation(draft, main) => {
                codex_settings::subagent::choose((**draft).clone(), *main, target)
            }
        };
        SelectionItem {
            name: match label {
                Some(label) => format!("{label} · {name}"),
                None => name,
            },
            search_value,
            description,
            is_current: current,
            ..self.setting_action(event)
        }
    }
}
