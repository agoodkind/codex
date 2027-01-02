//! Model, collaboration, and reasoning popups for `ChatWidget`.
//!
//! These surfaces are tightly related because changing one often redirects
//! into another, especially while Plan mode is active.

use super::provider_models::team;
use super::provider_models::team::TEAM_ADVANCED_VIEW_ID;
use super::provider_models::team::TEAM_REASONING_VIEW_ID;
use super::provider_models::team::TeamModelSelection;
use super::session_model_selection::PickerScope;
use super::*;
use crate::bottom_pane::SelectionDescriptionLayout;
use crate::bottom_pane::delegation_columns;
use crate::model_catalog::LUNA_RESERVE_MODEL;
use crate::update_versions::ServerVersionNoticeKind;
use crate::update_versions::server_version_notice_kind;

mod fork; // [ag]

const ULTRA_REASONING_CONCURRENCY_WARNING_THRESHOLD: usize = 8;
pub(super) const MODEL_OPTIONS_VIEW_ID: &str = "model-options";
pub(super) const MODEL_LOADING_VIEW_ID: &str = "model-loading";
pub(super) const MODEL_SELECTION_VIEW_ID: &str = "model-selection";
pub(super) const ALL_MODELS_SELECTION_VIEW_ID: &str = "all-models-selection";
pub(super) const DELEGATION_MODEL_ROW_KEY: &str = "\0delegation"; // [ag]

impl ChatWidget {
    /// Open a popup to choose a quick auto model. Selecting "All models"
    /// opens the full picker with every available preset.
    pub(crate) fn open_model_popup(&mut self) {
        self.open_model_picker(/*from_model_command*/ false);
    }

    pub(crate) fn open_model_command_popup(&mut self) {
        self.open_model_picker(/*from_model_command*/ true);
    }

    fn open_model_picker(&mut self, from_model_command: bool) {
        if self.workspace_pending() {
            self.report_pending_workspace("model");
            return;
        }
        if !self.is_session_configured() {
            self.add_info_message(
                "Model selection is disabled until startup completes.".to_string(),
                /*hint*/ None,
            );
            return;
        }

        if let Some(message) = self.model_picker_unavailable() {
            self.add_info_message(message, /*hint*/ None);
            return;
        }

        let presets: Vec<ModelPreset> = match self.model_catalog.try_list_models() {
            Ok(models) => models,
            Err(_) => {
                self.add_info_message(
                    "Models are being updated; please try /model again in a moment.".to_string(),
                    /*hint*/ None,
                );
                return;
            }
        };
        let request_id = uuid::Uuid::new_v4();
        self.model_popup_request_id = Some(request_id);
        self.start_provider_picker(request_id, from_model_command);
        if presets.is_empty() || self.can_replace_missing_provider() {
            self.bottom_pane.show_selection_view(SelectionViewParams {
                view_id: Some(MODEL_LOADING_VIEW_ID),
                title: Some("Loading models…".into()),
                ..SelectionViewParams::picker()
            });
        } else {
            self.open_model_popup_with_presets(presets);
        }
        // Show cached choices immediately and update any still-present picker when the reply arrives.
        self.app_event_tx.send(AppEvent::FetchModels { request_id });
    }

    pub(super) fn model_menu_header(&self, title: &str, subtitle: &str) -> Box<dyn Renderable> {
        let title = title.to_string();
        let subtitle = subtitle.to_string();
        let mut header = vec![Line::from(title.bold())];
        if !subtitle.is_empty() {
            header.push(Line::from(subtitle.dim()));
        }
        if let Some(selection) = &self.cloud_picker_selection {
            let effort = selection
                .effort
                .as_ref()
                .map_or_else(|| "server effort".to_string(), Self::reasoning_effort_label);
            header.push(
                format!("Accepted for future turns: {} · {effort}", selection.model)
                    .dim()
                    .into(),
            );
        }
        if let Some(warning) = self.model_menu_warning_line(codex_build_info::runtime_version()) {
            header.push(warning);
        }
        self.model_picker_header(header, /*team*/ false)
    }

    pub(super) fn model_picker_header(
        &self,
        mut header: Vec<Line<'static>>,
        team: bool,
    ) -> Box<dyn Renderable> {
        if !team {
            if self.can_replace_missing_provider() {
                header.push("Codex remembers this choice for this chat.".dim().into());
            } else if self.requires_session_model_selection() {
                if self.model_catalog.provider().is_none() {
                    header.push("Showing the server’s default models.".dim().into());
                }
                header.push("Changes apply only to this session.".dim().into());
            }
        }
        Box::new(Paragraph::new(header).wrap(Wrap { trim: false }))
    }

    pub(super) fn model_menu_warning_line(&self, client: &str) -> Option<Line<'static>> {
        if let Some(base_url) = self.custom_openai_base_url() {
            let warning = format!(
                "Warning: OpenAI base URL is overridden to {base_url}. Selecting models may not be supported or work properly."
            );
            return Some(Line::from(warning.red()));
        }

        let connection = self.remote_connection.as_ref()?;
        if !connection.is_local_daemon
            || !self.local_settings.tui.show_server_version_notice
            || self.restrict_model_picker_to_luna_reserve()
        {
            return None;
        }
        let server = connection.version.as_deref()?.strip_prefix('v')?;
        if server_version_notice_kind(client, server)? != ServerVersionNoticeKind::Older {
            return None;
        }
        let guidance = if connection.is_managed_daemon
            && self.config.features.enabled(Feature::DaemonUpdates)
        {
            " To update, see /daemon."
        } else {
            ""
        };
        let notice =
            format!("Older server v{server} may list fewer models than CLI v{client}.{guidance}");
        Some(notice.dim().into())
    }

    fn custom_openai_base_url(&self) -> Option<&str> {
        if !self.config.model_provider.is_openai() {
            return None;
        }

        let base_url = self.config.model_provider.base_url.as_ref()?;
        Self::custom_inference_endpoint(base_url)
    }

    pub(crate) fn custom_inference_endpoint(base_url: &str) -> Option<&str> {
        let trimmed = base_url.trim();
        if trimmed.is_empty() {
            return None;
        }

        let normalized = trimmed.trim_end_matches('/');
        if normalized == DEFAULT_OPENAI_BASE_URL {
            return None;
        }

        Some(trimmed)
    }

    pub(crate) fn open_model_popup_with_presets(&mut self, presets: Vec<ModelPreset>) {
        if self.restrict_model_picker_to_luna_reserve() {
            self.open_luna_reserve_model_popup(presets, MODEL_SELECTION_VIEW_ID);
            return;
        }
        if self.fork.provider_picker.has_providers() {
            self.refresh_provider_picker();
            return;
        }
        let presets: Vec<ModelPreset> = presets
            .into_iter()
            .filter(|preset| preset.show_in_picker)
            .filter_map(|preset| self.model_for_selection(preset))
            .collect();

        let (current_model, _) = self.selected_model_and_effort();
        let current_label = presets
            .iter()
            .find(|preset| preset.model.as_str() == current_model)
            .map(|preset| preset.display_name.clone())
            .unwrap_or_else(|| self.model_display_name_for(&current_model).to_string());

        let (mut auto_presets, other_presets): (Vec<ModelPreset>, Vec<ModelPreset>) = presets
            .into_iter()
            .partition(|preset| Self::is_auto_model(&preset.model));

        if auto_presets.is_empty() {
            self.open_all_models_popup_with_view_id(other_presets, MODEL_SELECTION_VIEW_ID);
            return;
        }

        auto_presets.sort_by_key(|preset| Self::auto_model_order(&preset.model));
        let mut model_ids: Vec<String> = auto_presets
            .iter()
            .map(|preset| preset.model.clone())
            .collect();
        let mut items: Vec<SelectionItem> = auto_presets
            .into_iter()
            .map(|preset| {
                let description =
                    (!preset.description.is_empty()).then_some(preset.description.clone());
                let model = preset.model.clone();
                let requires_advanced_selection =
                    Self::is_advanced_reasoning_effort(&preset.default_reasoning_effort)
                        || preset
                            .supported_reasoning_efforts
                            .iter()
                            .any(|option| Self::is_advanced_reasoning_effort(&option.effort));
                let actions: Vec<SelectionAction> = if requires_advanced_selection {
                    let preset_for_action = preset.clone();
                    let scoped = self.scope_model_picker_event();
                    vec![Box::new(move |tx| {
                        tx.send(scoped(AppEvent::OpenReasoningPopup {
                            model: preset_for_action.clone(),
                        }));
                    })]
                } else {
                    self.model_selection_actions(
                        model.clone(),
                        Some(preset.default_reasoning_effort.clone()),
                    )
                };
                SelectionItem {
                    name: preset.display_name.clone(),
                    selected_note: Some(Self::model_details(&preset)),
                    description,
                    is_current: model.as_str() == current_model,
                    secondary_action: if requires_advanced_selection {
                        None
                    } else {
                        self.session_model_shortcut(
                            model.clone(),
                            Some(preset.default_reasoning_effort),
                        )
                    },
                    actions,
                    dismiss_on_select: !requires_advanced_selection,
                    dismiss_parent_on_child_accept: requires_advanced_selection,
                    ..Default::default()
                }
            })
            .collect();

        if !other_presets.is_empty() {
            model_ids.push("All models".to_string());
            let scoped = self.scope_model_picker_event();
            let actions: Vec<SelectionAction> = vec![Box::new(move |tx| {
                tx.send(scoped(AppEvent::OpenAllModelsPopup));
            })];

            let is_current = !items.iter().any(|item| item.is_current);
            let description = Some(format!(
                "Choose a specific model and reasoning level (current: {current_label})"
            ));

            items.push(SelectionItem {
                name: "All models".to_string(),
                description,
                is_current,
                actions,
                dismiss_on_select: true,
                ..Default::default()
            });
        }

        let header = self.model_menu_header(
            "Select Model",
            "Pick a quick auto mode or browse all models.",
        );
        self.show_model_selection_view(
            model_ids,
            SelectionViewParams {
                view_id: Some(MODEL_SELECTION_VIEW_ID),
                items,
                header,
                ..SelectionViewParams::picker()
            },
        );
    }

    pub(super) fn is_auto_model(model: &str) -> bool {
        model.starts_with("codex-auto-")
    }

    fn auto_model_order(model: &str) -> usize {
        match model {
            "codex-auto-fast" => 0,
            "codex-auto-balanced" => 1,
            "codex-auto-thorough" => 2,
            _ => 3,
        }
    }

    pub(crate) fn open_all_models_popup(&mut self) {
        if self.restrict_model_picker_to_luna_reserve() {
            self.open_luna_reserve_model_popup(
                self.model_catalog.try_list_models().unwrap_or_default(),
                ALL_MODELS_SELECTION_VIEW_ID,
            );
            return;
        }
        let presets = self
            .model_catalog
            .try_list_models()
            .unwrap_or_default()
            .into_iter()
            .filter(|preset| preset.show_in_picker && !Self::is_auto_model(&preset.model))
            .filter_map(|preset| self.model_for_selection(preset))
            .collect();
        self.open_all_models_popup_with_view_id(presets, ALL_MODELS_SELECTION_VIEW_ID);
    }

    fn open_all_models_popup_with_view_id(
        &mut self,
        presets: Vec<ModelPreset>,
        view_id: &'static str,
    ) {
        if presets.is_empty()
            && (view_id != MODEL_SELECTION_VIEW_ID || !self.offers_delegation_in_model_picker())
        {
            self.bottom_pane.dismiss_view_by_id(view_id);
            self.add_info_message(
                "No additional models are available right now.".to_string(),
                /*hint*/ None,
            );
            return;
        }

        let mut items: Vec<SelectionItem> = Vec::new();
        let model_ids = presets.iter().map(|preset| preset.model.clone()).collect();
        let (current_model, _) = self.selected_model_and_effort();
        for preset in presets.into_iter() {
            let description =
                (!preset.description.is_empty()).then_some(preset.description.to_string());
            let is_current = preset.model == current_model;
            let direct_effort = match preset.supported_reasoning_efforts.as_slice() {
                [] => Some(preset.default_reasoning_effort.clone()),
                [option] => Some(option.effort.clone()),
                _ => None,
            }
            .filter(|effort| !Self::is_advanced_reasoning_effort(effort));
            let single_supported_effort = direct_effort.is_some();
            let preset_for_action = preset.clone();
            let scoped = self.scope_model_picker_event();
            let actions: Vec<SelectionAction> = vec![Box::new(move |tx| {
                let preset_for_event = preset_for_action.clone();
                tx.send(scoped(AppEvent::OpenReasoningPopup {
                    model: preset_for_event,
                }));
            })];
            items.push(SelectionItem {
                name: preset.display_name.clone(),
                selected_note: Some(Self::model_details(&preset)),
                description,
                is_current,
                secondary_action: direct_effort.and_then(|effort| {
                    self.session_model_shortcut(preset.model.clone(), Some(effort))
                }),
                actions,
                dismiss_on_select: single_supported_effort,
                dismiss_parent_on_child_accept: !single_supported_effort,
                ..Default::default()
            });
        }

        let header = self.model_menu_header("Select Model and Effort", "");
        self.show_model_selection_view(
            model_ids,
            SelectionViewParams {
                view_id: Some(view_id),
                items,
                header,
                ..SelectionViewParams::picker()
            },
        );
    }

    fn model_selection_actions(
        &self,
        model_for_action: String,
        effort_for_action: Option<ReasoningEffortConfig>,
    ) -> Vec<SelectionAction> {
        let scope = self.picker_scope(&model_for_action, effort_for_action.as_ref());
        if matches!(scope, PickerScope::Session) && model_for_action != LUNA_RESERVE_MODEL {
            return vec![self.select_session_model_action(model_for_action, effort_for_action)];
        }
        let warning = effort_for_action
            .as_ref()
            .and_then(|effort| self.ultra_reasoning_concurrency_warning(effort));
        let thread_id = self.thread_id();
        let sparkle_thread = self.sparkle_thread_for_picker_action(&model_for_action);
        let scoped = self.scope_model_picker_event();
        vec![Box::new(move |tx| {
            if model_for_action == LUNA_RESERVE_MODEL {
                // Reserve is temporary: update the active task without persisting a model default.
                if let Some(thread_id) = thread_id {
                    tx.send(scoped(AppEvent::UpdateLunaReserveReasoning {
                        thread_id,
                        effort: effort_for_action.clone(),
                    }));
                }
            } else if effort_for_action == Some(ReasoningEffortConfig::Ultra) {
                tx.send(scoped(
                    AstraModelPickerAction::ApplyAdvancedReasoning {
                        effort: ReasoningEffortConfig::Ultra,
                    }
                    .into_picker_event(sparkle_thread, model_for_action.clone()),
                ));
            } else if matches!(scope, PickerScope::PlanPrompt) {
                tx.send(scoped(AppEvent::OpenPlanReasoningScopePrompt {
                    model: model_for_action.clone(),
                    effort: effort_for_action.clone(),
                }));
            } else {
                tx.send(scoped(
                    AstraModelPickerAction::ApplyModelSelection {
                        effort: effort_for_action.clone(),
                    }
                    .into_picker_event(sparkle_thread, model_for_action.clone()),
                ));
            }
            if let Some(warning) = warning.clone() {
                tx.send(scoped(AppEvent::InsertHistoryCell(Box::new(
                    history_cell::new_warning_event(warning),
                ))));
            }
        })]
    }

    pub(super) fn should_prompt_plan_mode_reasoning_scope(
        &self,
        selected_model: &str,
        selected_effort: Option<ReasoningEffortConfig>,
    ) -> bool {
        if !self.collaboration_modes_enabled()
            || selected_model == LUNA_RESERVE_MODEL
            || self.active_mode_kind() != ModeKind::Plan
            || selected_model != self.current_model()
        {
            return false;
        }

        // Prompt whenever the selection is not a true no-op for both:
        // 1) the active Plan-mode effective reasoning, and
        // 2) the stored global defaults that would be updated by the fallback path.
        selected_effort != self.effective_reasoning_effort()
            || selected_model != self.current_collaboration_mode.model()
            || selected_effort != self.current_collaboration_mode.reasoning_effort()
    }

    pub(crate) fn open_plan_reasoning_scope_prompt(
        &mut self,
        model: String,
        effort: Option<ReasoningEffortConfig>,
    ) {
        let reasoning_phrase = match effort.as_ref() {
            Some(ReasoningEffortConfig::None) => "no reasoning".to_string(),
            Some(selected_effort) => {
                format!(
                    "{} reasoning",
                    Self::reasoning_effort_sentence_label(selected_effort)
                )
            }
            None => "the selected reasoning".to_string(),
        };
        let plan_only_description = format!("Always use {reasoning_phrase} in Plan mode");
        let plan_reasoning_source = if let Some(plan_override) =
            self.config.plan_mode_reasoning_effort.as_ref()
        {
            format!(
                "user-chosen Plan override ({})",
                Self::reasoning_effort_sentence_label(plan_override)
            )
        } else if let Some(plan_mask) = collaboration_modes::plan_mask(self.model_catalog.as_ref())
        {
            match plan_mask
                .reasoning_effort
                .as_ref()
                .and_then(|effort| effort.as_ref())
            {
                Some(plan_effort) => format!(
                    "built-in Plan default ({})",
                    Self::reasoning_effort_sentence_label(plan_effort)
                ),
                None => "built-in Plan default (no reasoning)".to_string(),
            }
        } else {
            "built-in Plan default".to_string()
        };
        let all_modes_description = format!(
            "Set the global default reasoning level and Plan mode override, replacing the current {plan_reasoning_source}"
        );
        let subtitle = format!("Choose where to apply {reasoning_phrase}.");
        let warning = effort
            .as_ref()
            .and_then(|effort| self.ultra_reasoning_concurrency_warning(effort));
        let sparkle_thread = self.sparkle_thread_for_picker_action(&model);

        let scoped = self.scope_model_picker_event();
        let plan_only_actions: Vec<SelectionAction> = vec![Box::new({
            let model = model.clone();
            let effort = effort.clone();
            let warning = warning.clone();
            move |tx| {
                tx.send(scoped(
                    AstraModelPickerAction::UpdateModel
                        .into_picker_event(sparkle_thread, model.clone()),
                ));
                tx.send(scoped(AppEvent::UpdatePlanModeReasoningEffort(
                    effort.clone(),
                )));
                tx.send(scoped(AppEvent::PersistPlanModeReasoningEffort(
                    effort.clone(),
                )));
                if let Some(warning) = warning.clone() {
                    tx.send(scoped(AppEvent::InsertHistoryCell(Box::new(
                        history_cell::new_warning_event(warning),
                    ))));
                }
            }
        })];
        let scoped = self.scope_model_picker_event();
        let all_modes_actions: Vec<SelectionAction> = vec![Box::new(move |tx| {
            tx.send(scoped(
                AstraModelPickerAction::UpdateModel
                    .into_picker_event(sparkle_thread, model.clone()),
            ));
            tx.send(scoped(AppEvent::UpdateReasoningEffort(effort.clone())));
            tx.send(scoped(AppEvent::UpdatePlanModeReasoningEffort(
                effort.clone(),
            )));
            tx.send(scoped(AppEvent::PersistPlanModeReasoningEffort(
                effort.clone(),
            )));
            tx.send(scoped(AppEvent::PersistModelSelection {
                model: model.clone(),
                effort: effort.clone(),
            }));
            if let Some(warning) = warning.clone() {
                tx.send(scoped(AppEvent::InsertHistoryCell(Box::new(
                    history_cell::new_warning_event(warning),
                ))));
            }
        })];

        self.bottom_pane.show_selection_view(SelectionViewParams {
            view_id: Some(MODEL_OPTIONS_VIEW_ID),
            title: Some(PLAN_MODE_REASONING_SCOPE_TITLE.to_string()),
            subtitle: Some(subtitle),
            items: vec![
                SelectionItem {
                    name: PLAN_MODE_REASONING_SCOPE_PLAN_ONLY.to_string(),
                    description: Some(plan_only_description),
                    actions: plan_only_actions,
                    dismiss_on_select: true,
                    ..Default::default()
                },
                SelectionItem {
                    name: PLAN_MODE_REASONING_SCOPE_ALL_MODES.to_string(),
                    description: Some(all_modes_description),
                    actions: all_modes_actions,
                    dismiss_on_select: true,
                    ..Default::default()
                },
            ],
            ..SelectionViewParams::picker()
        });
        self.notify(Notification::PlanModePrompt {
            title: PLAN_MODE_REASONING_SCOPE_TITLE.to_string(),
        });
    }

    fn provider_effort_actions(
        &self,
        provider: Option<&str>,
        model: String,
        effort: Option<ReasoningEffortConfig>,
        team: Option<&TeamModelSelection>,
    ) -> Vec<SelectionAction> {
        let Some(provider) = provider else {
            return self.model_selection_actions(model, effort);
        };
        if let Some(team) = team {
            return vec![team.pick_action(provider.to_owned(), model, effort)];
        }
        let scoped = self.scope_model_picker_event();
        let provider = provider.to_owned();
        let warning = effort
            .as_ref()
            .and_then(|effort| self.ultra_reasoning_concurrency_warning(effort));
        vec![Box::new(move |tx| {
            tx.send(scoped(AppEvent::SelectProviderModel {
                provider: provider.clone(),
                model: model.clone(),
                effort: effort.clone(),
            }));
            if let Some(warning) = warning.clone() {
                tx.send(scoped(AppEvent::InsertHistoryCell(Box::new(
                    history_cell::new_warning_event(warning),
                ))));
            }
        })]
    }

    /// Open a popup to choose the standard reasoning effort for the given model.
    ///
    /// Max and Ultra require an explicit second step so expensive efforts cannot
    /// be selected accidentally while moving through the normal effort scale.
    pub(crate) fn open_reasoning_popup(&mut self, preset: ModelPreset) {
        self.open_provider_reasoning_popup(preset, None);
    }

    pub(crate) fn open_provider_reasoning_popup(
        &mut self,
        preset: ModelPreset,
        provider: Option<String>,
    ) {
        self.open_reasoning_picker(preset, provider, None);
    }

    pub(super) fn open_reasoning_picker(
        &mut self,
        preset: ModelPreset,
        provider: Option<String>,
        team: Option<&TeamModelSelection>,
    ) {
        let default_effort = preset.default_reasoning_effort.clone();
        let supported = &preset.supported_reasoning_efforts;

        let warn_effort = if supported
            .iter()
            .any(|option| option.effort == ReasoningEffortConfig::XHigh)
        {
            Some(ReasoningEffortConfig::XHigh)
        } else if supported
            .iter()
            .any(|option| option.effort == ReasoningEffortConfig::High)
        {
            Some(ReasoningEffortConfig::High)
        } else {
            None
        };
        let warning_text = warn_effort.as_ref().map(|effort| {
            let effort_label = Self::reasoning_effort_label(effort);
            format!("⚠ {effort_label} reasoning effort can quickly consume Plus plan rate limits")
        });
        let warn_for_model = preset.model.starts_with("gpt-5.1-codex")
            || preset.model.starts_with("gpt-5.1-codex-max")
            || preset.model.starts_with("gpt-5.2");

        let mut all_choices: Vec<ReasoningEffortConfig> = supported
            .iter()
            .map(|option| option.effort.clone())
            .collect();
        // [ag] Without a declared effort list, an API key provider chooses its own default.
        let provider_default = provider.as_deref().is_some_and(|id| id != "openai");
        if all_choices.is_empty() && provider_default {
            for action in
                self.provider_effort_actions(provider.as_deref(), preset.model, None, team)
            {
                action(&self.app_event_tx);
            }
            return;
        }
        if all_choices.is_empty() {
            all_choices.push(default_effort.clone());
        }
        let (choices, advanced_choices): (Vec<_>, Vec<_>) = all_choices
            .into_iter()
            .partition(|effort| !Self::is_advanced_reasoning_effort(effort));

        if !provider_default && choices.len() == 1 && advanced_choices.is_empty() {
            for action in self.provider_effort_actions(
                provider.as_deref(),
                preset.model,
                choices.first().cloned(),
                team,
            ) {
                action(&self.app_event_tx);
            }
            return;
        }

        let default_choice =
            self.picker_default_effort(provider.as_deref(), &preset, &choices, team.is_some());

        let model_slug = preset.model.to_string();
        let model_label = preset.display_name.clone();
        let (is_current_model, current_effort) =
            self.reasoning_picker_current(&preset, provider.as_deref(), team);
        let mut items: Vec<SelectionItem> = Vec::new();
        for choice in choices.iter() {
            let effort = choice.clone();
            let mut effort_label = if team.is_some() {
                team::effort_label(&effort)
            } else {
                Self::reasoning_effort_label(&effort)
            };
            if Some(choice) == default_choice.as_ref() {
                effort_label.push_str(" (default)");
            }

            let description = supported
                .iter()
                .find(|option| option.effort == effort)
                .map(|option| option.description.to_string())
                .filter(|text| !text.is_empty());

            let show_warning = provider.as_deref().is_none_or(|id| id == "openai")
                && warn_for_model
                && warn_effort.as_ref() == Some(&effort);
            let selected_description = if team.is_none() && show_warning {
                warning_text.as_ref().map(|warning_message| {
                    description.as_ref().map_or_else(
                        || warning_message.clone(),
                        |d| format!("{d}\n{warning_message}"),
                    )
                })
            } else {
                None
            };
            let (category_tag, description) = match team.and_then(|_| team::effort_example(choice))
            {
                Some((best_for, example)) => (Some(best_for.into()), Some(example.into())),
                None => (None, description),
            };

            let choice_effort = Some(effort);
            let actions = self.provider_effort_actions(
                provider.as_deref(),
                model_slug.clone(),
                choice_effort.clone(),
                team,
            );

            items.push(SelectionItem {
                name: effort_label,
                category_tag,
                description,
                selected_description,
                is_current: is_current_model && Some(choice) == current_effort.as_ref(),
                secondary_action: provider
                    .is_none()
                    .then(|| self.session_model_shortcut(model_slug.clone(), choice_effort))
                    .flatten(),
                actions,
                dismiss_on_select: true,
                ..Default::default()
            });
        }

        if !advanced_choices.is_empty() {
            let advanced_label = advanced_choices
                .iter()
                .map(Self::reasoning_effort_label)
                .collect::<Vec<_>>()
                .join(" and ");
            let verb = if advanced_choices.len() == 1 {
                "consumes"
            } else {
                "consume"
            };
            let action: SelectionAction =
                if let (Some(team), Some(provider)) = (team, provider.as_ref()) {
                    team.reasoning_action(TEAM_REASONING_VIEW_ID, provider.clone(), preset, true)
                } else {
                    let scoped = self.scope_model_picker_event();
                    let provider = provider.clone();
                    Box::new(move |tx| {
                        let event = if let Some(provider) = &provider {
                            AppEvent::ProviderReasoning {
                                provider: provider.clone(),
                                model: preset.clone(),
                                advanced: true,
                            }
                        } else {
                            AppEvent::OpenAdvancedReasoningPopup {
                                model: preset.clone(),
                            }
                        };
                        tx.send(scoped(event));
                    })
                };
            items.push(SelectionItem {
                name: if team.is_some() {
                    "More Reasoning…"
                } else {
                    "More reasoning…"
                }
                .to_owned(),
                description: Some(format!("{advanced_label} {verb} usage limits faster")),
                is_current: is_current_model
                    && current_effort
                        .as_ref()
                        .is_some_and(Self::is_advanced_reasoning_effort),
                actions: vec![action],
                dismiss_parent_on_child_accept: true,
                ..Default::default()
            });
        }

        let title = format!("Select Reasoning Level for {model_label}");
        let initial_selected_idx =
            reasoning_initial_selection(&items, &choices, default_choice.as_ref(), team.is_some());
        if team.is_some() {
            items.push(SelectionItem::back());
        }

        let mut params = SelectionViewParams {
            view_id: Some(if team.is_some() {
                TEAM_REASONING_VIEW_ID
            } else {
                MODEL_OPTIONS_VIEW_ID
            }),
            items,
            initial_selected_idx,
            ..SelectionViewParams::picker()
        };
        if team.is_some() {
            let mut guidance = team::EFFORT_GUIDANCE.to_owned();
            if warn_for_model
                && provider.as_deref().is_none_or(|id| id == "openai")
                && let Some(effort) = warn_effort
            {
                let label = Self::reasoning_effort_label(&effort);
                guidance.push_str(&format!(
                    " {label} effort can quickly use up Plus plan limits."
                ));
            }
            params.title = Some(title);
            params.subtitle = Some(guidance);
            params.description_layout = SelectionDescriptionLayout::Columns;
            params = delegation_columns(params, Some(team::EFFORT_COLUMNS));
        } else {
            params.header = self.model_picker_header(vec![Line::from(title.bold())], false);
        }
        self.bottom_pane.show_selection_view(params);
    }

    /// Open the explicit Max/Ultra effort picker for the given model.
    pub(crate) fn open_advanced_reasoning_popup(&mut self, preset: ModelPreset) {
        self.open_provider_advanced_reasoning_popup(preset, None);
    }

    pub(crate) fn open_provider_advanced_reasoning_popup(
        &mut self,
        preset: ModelPreset,
        provider: Option<String>,
    ) {
        self.open_advanced_reasoning_picker(preset, provider, None);
    }

    pub(super) fn open_advanced_reasoning_picker(
        &mut self,
        preset: ModelPreset,
        provider: Option<String>,
        team: Option<&TeamModelSelection>,
    ) {
        let mut choices = preset
            .supported_reasoning_efforts
            .iter()
            .map(|option| option.effort.clone())
            .filter(Self::is_advanced_reasoning_effort)
            .collect::<Vec<_>>();
        if choices.is_empty()
            && Self::is_advanced_reasoning_effort(&preset.default_reasoning_effort)
        {
            choices.push(preset.default_reasoning_effort.clone());
        }
        choices.sort_by_key(|effort| matches!(effort, ReasoningEffortConfig::Ultra));
        if choices.is_empty() {
            return;
        }

        let model_slug = preset.model.to_string();
        let (is_current_model, highlight_choice) =
            self.reasoning_picker_current(&preset, provider.as_deref(), team);
        let mut items = Vec::new();
        for effort in &choices {
            let description = match effort {
                ReasoningEffortConfig::Max => {
                    "For difficult problems when quality matters more than speed · higher usage"
                }
                ReasoningEffortConfig::Ultra => {
                    "For demanding work using multiple agents · highest usage"
                }
                _ => unreachable!("advanced choices are limited to Max and Ultra"),
            };
            let actions = self.provider_effort_actions(
                provider.as_deref(),
                model_slug.clone(),
                Some(effort.clone()),
                team,
            );

            items.push(SelectionItem {
                name: Self::reasoning_effort_label(effort),
                description: Some(description.to_string()),
                is_current: is_current_model && Some(effort) == highlight_choice.as_ref(),
                secondary_action: provider
                    .is_none()
                    .then(|| self.session_model_shortcut(model_slug.clone(), Some(effort.clone())))
                    .flatten(),
                actions,
                dismiss_on_select: true,
                ..Default::default()
            });
        }

        let initial_selected_idx = team.and_then(|_| {
            let default_choice =
                self.picker_default_effort(provider.as_deref(), &preset, &choices, true);
            reasoning_initial_selection(&items, &choices, default_choice.as_ref(), true)
        });
        if team.is_some() {
            items.push(SelectionItem::back());
        }
        let mut params = SelectionViewParams {
            view_id: Some(if team.is_some() {
                TEAM_ADVANCED_VIEW_ID
            } else {
                MODEL_OPTIONS_VIEW_ID
            }),
            items,
            initial_selected_idx,
            ..SelectionViewParams::picker()
        };
        if team.is_some() {
            params.auto_number_shortcuts = false;
            params.title = Some("Advanced Reasoning".to_owned());
            params.subtitle = Some("These levels use more of the account's allowance.".to_owned());
            params.fork_style = true;
            params.description_layout = SelectionDescriptionLayout::Columns;
        } else {
            params.header = self.model_picker_header(
                vec![
                    Line::from("Advanced Reasoning".bold()),
                    Line::from("⚠ Consumes usage limits faster".cyan()),
                ],
                false,
            );
        }
        self.bottom_pane.show_selection_view(params);
    }

    fn reasoning_picker_current(
        &self,
        preset: &ModelPreset,
        provider: Option<&str>,
        team: Option<&TeamModelSelection>,
    ) -> (bool, Option<ReasoningEffortConfig>) {
        if let (Some(team), Some(provider)) = (team, provider) {
            return (
                team.is_current_model(provider, &preset.model),
                team.current_effort(),
            );
        }
        let (current_model, current_effort) = self.selected_model_and_effort();
        (
            current_model == preset.model
                && provider.is_none_or(|provider| provider == self.config.model_provider_id),
            current_effort,
        )
    }

    pub(crate) fn is_advanced_reasoning_effort(effort: &ReasoningEffortConfig) -> bool {
        matches!(
            effort,
            ReasoningEffortConfig::Max | ReasoningEffortConfig::Ultra
        )
    }

    pub(crate) fn reasoning_effort_label(effort: &ReasoningEffortConfig) -> String {
        match effort {
            ReasoningEffortConfig::None => "None".to_string(),
            ReasoningEffortConfig::Minimal => "Minimal".to_string(),
            ReasoningEffortConfig::Low => "Low".to_string(),
            ReasoningEffortConfig::Medium => "Medium".to_string(),
            ReasoningEffortConfig::High => "High".to_string(),
            ReasoningEffortConfig::XHigh => "Extra high".to_string(),
            ReasoningEffortConfig::Max => "Max".to_string(),
            ReasoningEffortConfig::Ultra => "Ultra".to_string(),
            ReasoningEffortConfig::Persistent => "Persistent".to_string(),
            ReasoningEffortConfig::Custom(value) => value.clone(),
        }
    }

    pub(super) fn reasoning_effort_sentence_label(effort: &ReasoningEffortConfig) -> String {
        match effort {
            ReasoningEffortConfig::Custom(value) => value.clone(),
            effort => Self::reasoning_effort_label(effort).to_lowercase(),
        }
    }

    pub(super) fn ultra_reasoning_concurrency_warning(
        &self,
        effort: &ReasoningEffortConfig,
    ) -> Option<String> {
        if effort != &ReasoningEffortConfig::Ultra {
            return None;
        }

        let max_threads = self
            .config
            .multi_agent_v2
            .max_concurrent_threads_per_session;
        if max_threads < ULTRA_REASONING_CONCURRENCY_WARNING_THRESHOLD {
            return None;
        }

        let max_subagents = max_threads.saturating_sub(1);
        Some(format!(
            "Ultra reasoning may proactively use multiple agents. This session is configured for \
             {max_threads} concurrent threads with up to {max_subagents} subagents which can \
             increase usage quickly. Consider setting \
             features.multi_agent_v2.max_concurrent_threads_per_session below 8."
        ))
    }
}

fn reasoning_initial_selection(
    items: &[SelectionItem],
    choices: &[ReasoningEffortConfig],
    default: Option<&ReasoningEffortConfig>,
    prefer_current: bool,
) -> Option<usize> {
    if prefer_current && let Some(index) = items.iter().position(|item| item.is_current) {
        return Some(index);
    }
    choices.iter().position(|choice| Some(choice) == default)
}
