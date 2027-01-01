//! [ag] Resolve provider catalogs and save fork preferences in their owning configuration.
mod delegation;
use super::App;
use super::provider;
use crate::app_event::AppEvent;
use crate::app_server_session::AppServerSession;
use crate::bottom_pane::custom_prompt_view::CustomPromptView;
use crate::config_panel::fork;
use crate::config_panel::fork::Event;
use crate::config_panel::fork::Page;
use crate::config_update;
use crate::legacy_core::config::edit::ConfigEdit;
use crate::legacy_core::config::edit::ConfigEditsBuilder;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::config_toml::delegation::Target;
use codex_settings::LocalEdit;
use codex_settings::PreferenceEdit;
use codex_settings::percentage;
use codex_settings::picker::Destination;
pub(crate) use delegation::TeamSetup;

impl App {
    pub(super) async fn handle_fork_setting(
        &mut self,
        server: &mut AppServerSession,
        event: Event,
    ) {
        if self.chat_widget.workspace_pending()
            && let Event::Open(page) = &event
            && crate::config_panel::ConfigEditor::Fork(*page).requires_workspace()
        {
            self.chat_widget
                .report_config_save_error(crate::config_panel::WORKSPACE_REQUIRED.into());
            return;
        }
        match event {
            Event::Open(Page::Stash) => {
                let keymap = self.keymap.clone();
                self.chat_widget.open_keymap_action_menu(
                    "composer".into(),
                    "stash".into(),
                    &keymap,
                );
            }
            Event::Open(page @ (Page::TitleModel | Page::SuggestionModel)) => {
                self.chat_widget
                    .open_settings_picker(server, Destination::Feature(page));
            }
            Event::Open(Page::ModelPicker) => {
                self.chat_widget
                    .open_settings_picker(server, Destination::Preferences);
            }
            Event::Open(Page::Subagent) => self.open_delegation(),
            Event::Open(page) => {
                let view = fork::menu(page, &self.local_settings);
                self.chat_widget.show_selection_view(view);
            }
            Event::EnterModel(page, provider) => {
                let tx = self.app_event_tx.clone();
                let scoped = self.chat_widget.scope_model_picker_event();
                let mut view = CustomPromptView::new(
                    format!("Model for {provider}"),
                    "Enter a model ID".into(),
                    String::new(),
                    None,
                    Box::new(move |model| {
                        tx.send(scoped(AppEvent::ForkSetting(Event::SetFeatureModel(
                            page,
                            Some(Target {
                                provider: provider.clone(),
                                model,
                            }),
                        ))))
                    }),
                );
                view.set_keymap_bindings(&self.keymap);
                self.chat_widget.show_bottom_pane_view(Box::new(view));
            }
            Event::SetFeatureModel(page, target) => {
                let outcome = self.persist_feature_model(server, page, target).await;
                self.finish_preference(page, outcome);
            }
            Event::Delegation(action) => {
                if let Err(error) = self.delegation_action(server, *action).await {
                    self.chat_widget
                        .add_error_message(format!("Delegation: {error:#}"));
                }
            }
            Event::PickEffort {
                provider,
                model,
                efforts,
            } => {
                let view = fork::picker_efforts(&self.local_settings, provider, model, efforts);
                self.chat_widget.show_selection_view(view);
            }
            Event::PickPlanEffort {
                provider,
                preference,
                efforts,
            } => {
                let view =
                    fork::picker_plan_efforts(&self.local_settings, provider, preference, efforts);
                self.chat_widget.show_selection_view(view);
            }
            Event::SaveModel(provider, preference, plan) => {
                let notice = self
                    .persist_model_preference(server, provider, preference, plan)
                    .await
                    .err()
                    .map(|error| format!("Could not save the model preference: {error:#}"));
                self.chat_widget.refresh_config_panel(notice);
            }
            Event::Type(page) => {
                let tx = self.app_event_tx.clone();
                let (title, hint) = page.input();
                let mut view = CustomPromptView::new(
                    title.into(),
                    hint.into(),
                    String::new(),
                    None,
                    Box::new(move |value| {
                        tx.send(AppEvent::ForkSetting(Event::Save(page, Some(value))))
                    }),
                );
                view.set_keymap_bindings(&self.keymap);
                self.chat_widget.show_bottom_pane_view(Box::new(view));
            }
            Event::Remove(name) => {
                self.save_fork_preference(server, Page::Hooks, Some(name), true)
                    .await;
            }
            Event::Save(page, value) => {
                self.save_fork_preference(server, page, value, false).await;
            }
        }
    }

    async fn persist_feature_model(
        &mut self,
        server: &mut AppServerSession,
        page: Page,
        target: Option<Target>,
    ) -> color_eyre::Result<()> {
        let edit = codex_settings::feature_edit(page, target)?;
        ConfigEditsBuilder::for_config_path(self.local_settings.user_config_path.as_path())
            .with_edits([config_edit(edit)])
            .apply()
            .await
            .map_err(|error| color_eyre::eyre::eyre!("{error:#}"))?;
        self.reload_fork_preferences(server, page, None).await
    }

    async fn persist_model_preference(
        &mut self,
        server: &mut AppServerSession,
        provider: String,
        preference: Option<ModelPickerPreference>,
        plan: Option<codex_protocol::openai_models::ReasoningEffort>,
    ) -> color_eyre::Result<()> {
        let edits = codex_settings::model_edits(provider, preference, plan);
        ConfigEditsBuilder::for_config_path(self.local_settings.user_config_path.as_path())
            .with_edits(edits.map(config_edit))
            .apply()
            .await
            .map_err(|error| color_eyre::eyre::eyre!("{error:#}"))?;
        self.reload_fork_preferences(server, Page::ModelPicker, None)
            .await
    }

    async fn save_fork_preference(
        &mut self,
        server: &mut AppServerSession,
        page: Page,
        value: Option<String>,
        remove: bool,
    ) {
        let outcome = self
            .persist_fork_preference(server, page, value.as_deref(), remove)
            .await;
        self.finish_preference(page, outcome);
    }

    fn finish_preference(&mut self, page: Page, outcome: color_eyre::Result<()>) {
        let notice = match outcome {
            Ok(()) => None,
            Err(error) => Some(format!("Could not apply {}: {error:#}", page.label())),
        };
        let parent = page.parent();
        if let Some(index) = self
            .chat_widget
            .selected_index_for_present_view(parent.label())
        {
            let mut params = fork::menu(parent, &self.local_settings);
            params.initial_selected_idx = Some(index.min(params.items.len().saturating_sub(1)));
            if notice.is_some() {
                params.subtitle = notice.clone();
            }
            self.chat_widget
                .replace_selection_view_if_present(parent.label(), params);
        }
        self.chat_widget.refresh_config_panel(notice);
    }

    async fn persist_fork_preference(
        &mut self,
        server: &mut AppServerSession,
        page: Page,
        value: Option<&str>,
        remove: bool,
    ) -> color_eyre::Result<()> {
        match codex_settings::preference_edit(&self.local_settings.tui, page, value, remove)? {
            PreferenceEdit::Server(value) => {
                let edit = match value {
                    Some(value) => config_update::replace_config_value(page.path(), value),
                    None => config_update::clear_config_value(page.path()),
                };
                let reply =
                    config_update::write_config_batch(server.request_handle(), vec![edit]).await?;
                if let Some(overridden) = reply.overridden_metadata {
                    color_eyre::eyre::bail!("{}", overridden.message);
                }
            }
            PreferenceEdit::Local(edit) => {
                ConfigEditsBuilder::for_config_path(self.local_settings.user_config_path.as_path())
                    .with_edits([config_edit(edit)])
                    .apply()
                    .await
                    .map_err(|error| color_eyre::eyre::eyre!("{error:#}"))?;
            }
        }
        self.reload_fork_preferences(server, page, value).await
    }

    async fn reload_fork_preferences(
        &mut self,
        server: &mut AppServerSession,
        page: Page,
        value: Option<&str>,
    ) -> color_eyre::Result<()> {
        let (mut resolved, _) = self.load_local_settings().await?;
        if server.uses_remote_workspace() {
            resolved.question_mode = self.local_settings.question_mode;
            resolved
                .delegation
                .clone_from(&self.local_settings.delegation);
            resolved.keep_recent_percent = self.local_settings.keep_recent_percent;
            if page == Page::Questions {
                resolved.question_mode = serde_json::from_value(serde_json::json!(value))?;
            } else if page == Page::Compaction {
                resolved.keep_recent_percent =
                    value.map(percentage).transpose()?.unwrap_or_default();
            }
        }
        self.local_settings.adopt_fork(&resolved);
        if page == Page::Hooks {
            server.refresh_hook_context(
                resolved
                    .tui
                    .prompt_hooks
                    .share_env
                    .iter()
                    .map(String::as_str),
            );
        }
        for (key, view) in self.thread_views.iter_mut() {
            let chat = &mut view.chat_widget;
            use codex_settings::ViewPreference;

            match page.view_preference(key.map(|id| id.backend_id), server.backend_id()) {
                ViewPreference::Reactions => {
                    chat.local_settings.tui.agent_reactions = resolved.tui.agent_reactions;
                    chat.config_panel_tui.agent_reactions = resolved.tui.agent_reactions;
                }
                ViewPreference::Reasoning => {
                    chat.local_settings.tui.reasoning = resolved.tui.reasoning;
                    chat.config_panel_tui.reasoning = resolved.tui.reasoning;
                    chat.request_redraw();
                }
                ViewPreference::Backend => {
                    chat.local_settings.adopt_fork(&resolved);
                    chat.config_panel_tui.clone_from(&chat.local_settings.tui);
                    if !resolved.tui.prompt_suggestions_enabled() {
                        chat.clear_prompt_suggestion();
                    }
                }
                ViewPreference::Skip => {}
            }
        }
        if !resolved.tui.prompt_suggestions_enabled() {
            self.threads.fork.suggestions.clear();
        }
        Ok(())
    }
}

fn config_edit(edit: LocalEdit) -> ConfigEdit {
    let segments = edit.segments;
    match edit.value {
        Some(value) => ConfigEdit::SetPath { segments, value },
        None => ConfigEdit::ClearPath { segments },
    }
}

#[cfg(test)]
mod agent_reactions_tests;

#[cfg(test)]
mod model_preference_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::test_support::make_test_app;
    use codex_config::config_toml::QuestionMode;
    use codex_config::types::InlineReasoningMode;
    use codex_config::types::ReasoningStatusMode;
    use pretty_assertions::assert_eq;

    #[tokio::test]
    async fn ag_fork_settings_save_and_reopen() -> color_eyre::Result<()> {
        let mut app = Box::pin(make_test_app()).await;
        let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
        app.bind_test_backend(server.backend_id());
        let path = app.local_settings.user_config_path.clone();
        for (page, value) in [
            (Page::Questions, "shortcut"),
            (Page::Compaction, "32"),
            (Page::Hooks, "REX_BLOCK"),
            (Page::Suggestions, "false"),
            (Page::AcceptKey, "space"),
            (Page::InlineReasoning, "collapse_on_completion"),
            (Page::ReasoningStatus, "hint"),
        ] {
            app.persist_fork_preference(&mut server, page, Some(value), false)
                .await?;
        }
        for (page, provider) in [
            (Page::TitleModel, "openai"),
            (Page::SuggestionModel, "gemini"),
        ] {
            app.persist_feature_model(
                &mut server,
                page,
                Some(Target {
                    provider: provider.into(),
                    model: "shared-id".into(),
                }),
            )
            .await?;
        }
        let (reopened, _) = app.load_local_settings().await?;
        assert_eq!(reopened.question_mode, QuestionMode::Shortcut);
        assert_eq!(reopened.keep_recent_percent, 32);
        assert_eq!(reopened.tui.prompt_hooks.share_env, vec!["REX_BLOCK"]);
        assert!(!reopened.tui.prompt_suggestions_enabled());
        assert_eq!(
            reopened.tui.suggestions.accept_key,
            codex_config::types::TuiPromptSuggestionKey::Space
        );
        assert_eq!(
            reopened.tui.suggestion_target(),
            (Some("gemini"), Some("shared-id"))
        );
        assert_eq!(
            reopened.tui.title_target(),
            (Some("openai"), Some("shared-id"))
        );
        assert_eq!(
            reopened.tui.reasoning.inline,
            InlineReasoningMode::CollapseOnCompletion
        );
        assert_eq!(reopened.tui.reasoning.status, ReasoningStatusMode::Hint);
        assert_eq!(
            app.chat_widget.local_settings.tui.reasoning,
            reopened.tui.reasoning
        );
        for (page, count, expected) in [
            (
                Page::InlineReasoning,
                5,
                "Expanded by default, collapse on completion",
            ),
            (Page::ReasoningStatus, 4, "Stop hint only"),
        ] {
            let menu = fork::menu(page, &reopened);
            let current = menu.items.iter().find(|item| item.is_current).unwrap();
            assert_eq!(menu.items.len(), count);
            assert_eq!(current.name, expected);
        }
        let menu = fork::menu(Page::InlineReasoning, &reopened);
        let latest = menu
            .items
            .iter()
            .find(|item| item.name == "Latest thought expanded")
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        latest.actions[0](&crate::app_event_sender::AppEventSender::new(tx));
        let AppEvent::ForkSetting(event) = rx.try_recv()? else {
            panic!("Expected a fork setting event");
        };
        app.handle_fork_setting(&mut server, event).await;
        let (reopened, _) = app.load_local_settings().await?;
        assert_eq!(
            reopened.tui.reasoning.inline,
            InlineReasoningMode::LatestExpanded
        );
        let saved = std::fs::read(path.as_path())?;
        for (page, value) in [
            (Page::Compaction, "100"),
            (Page::Hooks, "NAME=value"),
            (Page::InlineReasoning, "hint"),
            (Page::ReasoningStatus, "expanded"),
        ] {
            assert!(
                app.persist_fork_preference(&mut server, page, Some(value), false)
                    .await
                    .is_err()
            );
        }
        assert_eq!(std::fs::read(path.as_path())?, saved);
        app.persist_fork_preference(&mut server, Page::InlineReasoning, None, false)
            .await?;
        assert_eq!(
            app.local_settings.tui.reasoning.inline,
            InlineReasoningMode::Collapsed
        );
        assert_eq!(
            app.local_settings.tui.reasoning.status,
            ReasoningStatusMode::Hint
        );
        app.persist_fork_preference(&mut server, Page::ReasoningStatus, None, false)
            .await?;
        assert_eq!(
            app.local_settings.tui.reasoning.status,
            ReasoningStatusMode::Preview
        );
        app.persist_fork_preference(&mut server, Page::Hooks, Some("REX_BLOCK"), true)
            .await?;
        app.persist_feature_model(&mut server, Page::TitleModel, None)
            .await?;
        assert!(
            app.chat_widget
                .local_settings
                .tui
                .prompt_hooks
                .share_env
                .is_empty()
        );
        assert_eq!(
            app.chat_widget.local_settings.tui.title_target(),
            (None, None)
        );
        assert_eq!(
            app.chat_widget.local_settings.tui.suggestion_target(),
            (Some("gemini"), Some("shared-id"))
        );
        Ok(())
    }
}
