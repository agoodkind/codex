//! [ag] Resolve provider catalogs and save fork preferences in their owning configuration.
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
use crate::local_settings::LocalSettings;
use codex_app_server_protocol::ProviderSettings;
use codex_config::config_toml::ModelPickerPreference;
use codex_config::types::InlineReasoningMode;
use codex_config::types::ReasoningStatusMode;
use std::time::Duration;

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
            Event::Open(
                page @ (Page::TitleModel
                | Page::SuggestionModel
                | Page::SharedModel
                | Page::ModelPicker
                | Page::Subagent
                | Page::Provider),
            ) => {
                self.load_fork_catalog(server, page);
            }
            Event::Open(page) => {
                let view = fork::menu(page, &self.local_settings);
                self.chat_widget.show_selection_view(view);
            }
            Event::Catalog {
                page,
                dismissed,
                choices,
            } => {
                if matches!(dismissed.has_changed(), Ok(false)) {
                    let view = if page == Page::ModelPicker {
                        fork::picker_providers(&self.local_settings, choices)
                    } else if page == Page::Subagent {
                        fork::subagent::providers(&self.local_settings, choices)
                    } else {
                        fork::catalog(page, &self.local_settings.tui, choices)
                    };
                    self.chat_widget
                        .replace_selection_view_if_present(fork::LOADING, view);
                }
            }
            Event::PickRule(provider, model) => {
                let view = fork::subagent::rules(&self.local_settings, provider, model);
                self.chat_widget.show_selection_view(view);
            }
            Event::SaveSubagent(choice) => {
                let notice = self
                    .save_subagent_model(server, choice)
                    .await
                    .err()
                    .map(|error| format!("Could not save the subagent model: {error:#}"));
                self.chat_widget.refresh_config_panel(notice);
            }
            Event::PickModel(page, provider) => {
                let models = server.list_provider_models(provider.clone());
                self.load_fork_choices(
                    async move { models.await.map_err(|error| error.to_string()) },
                    move |dismissed, models| Event::Models {
                        page,
                        provider,
                        dismissed,
                        models,
                    },
                );
            }
            Event::Models {
                page,
                provider,
                dismissed,
                models,
            } => {
                if matches!(dismissed.has_changed(), Ok(false)) {
                    let view = if page == Page::Subagent {
                        fork::subagent::models(&self.local_settings, provider, models)
                    } else {
                        fork::picker_models(&self.local_settings, provider, models)
                    };
                    self.chat_widget
                        .replace_selection_view_if_present(fork::LOADING, view);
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
                let (title, hint) = match page {
                    Page::Compaction => (
                        "Keep recent history",
                        "Enter a whole percentage from 0 to 99",
                    ),
                    Page::Hooks => (
                        "Add an environment variable",
                        "Enter a variable name, such as REX_BLOCK",
                    ),
                    _ => (page.label(), "Enter a model ID"),
                };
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

    fn load_fork_choices<T: Send + 'static>(
        &mut self,
        fetch: impl Future<Output = Result<T, String>> + Send + 'static,
        complete: impl FnOnce(tokio::sync::watch::Receiver<()>, Result<T, String>) -> Event
        + Send
        + 'static,
    ) {
        let (view, mut dismissed) = provider::progress(fork::LOADING, "Loading choices…");
        self.chat_widget.show_selection_view(view);
        let tx = self.app_event_tx.clone();
        tokio::spawn(async move {
            let result = tokio::select! {
                _ = dismissed.changed() => return,
                result = tokio::time::timeout(Duration::from_secs(10), fetch) => {
                    result.unwrap_or_else(|_| Err("Model discovery timed out.".into()))
                }
            };
            tx.send(AppEvent::ForkSetting(complete(dismissed, result)));
        });
    }

    fn load_fork_catalog(&mut self, server: &AppServerSession, page: Page) {
        let provider = self
            .local_settings
            .tui
            .background
            .provider
            .as_ref()
            .unwrap_or(&self.chat_widget.config_ref().model_provider_id)
            .clone();
        let models = server.list_provider_models(provider);
        let handle = server.request_handle();
        self.load_fork_choices(
            async move {
                if matches!(page, Page::Provider | Page::ModelPicker | Page::Subagent) {
                    let list = provider::rpc::list_providers(&handle).await?;
                    return Ok(list
                        .data
                        .into_iter()
                        .filter(|p| {
                            if matches!(page, Page::ModelPicker | Page::Subagent) {
                                return crate::app_event::PickerProvider::eligible(p);
                            }
                            matches!(
                                p.settings,
                                ProviderSettings::OpenAi | ProviderSettings::CustomGateway { .. }
                            )
                        })
                        .map(|p| (p.id, p.name))
                        .collect());
                }
                models.await.map_err(|err| err.to_string()).map(|items| {
                    items
                        .into_iter()
                        .filter(|m| m.show_in_picker)
                        .map(|m| (m.model, m.display_name))
                        .collect()
                })
            },
            move |dismissed, choices| Event::Catalog {
                page,
                dismissed,
                choices,
            },
        );
    }

    async fn save_subagent_model(
        &mut self,
        server: &mut AppServerSession,
        choice: Option<codex_config::config_toml::SubagentModel>,
    ) -> color_eyre::Result<()> {
        let path = Page::Subagent.path();
        let edit = match &choice {
            Some(choice) => {
                config_update::replace_config_value(path, serde_json::to_value(choice)?)
            }
            None => config_update::clear_config_value(path),
        };
        let reply = config_update::write_config_batch(server.request_handle(), vec![edit]).await?;
        if let Some(overridden) = reply.overridden_metadata {
            color_eyre::eyre::bail!("{}", overridden.message);
        }
        self.local_settings.subagent_model = choice;
        self.reload_fork_preferences(server, Page::Subagent, None)
            .await
    }

    async fn persist_model_preference(
        &mut self,
        server: &mut AppServerSession,
        provider: String,
        preference: Option<ModelPickerPreference>,
        plan: Option<codex_protocol::openai_models::ReasoningEffort>,
    ) -> color_eyre::Result<()> {
        let segments = vec![
            "plan_mode_reasoning_effort_by_provider".into(),
            provider.clone(),
        ];
        let plan_edit = match plan {
            Some(effort) => ConfigEdit::SetPath {
                segments,
                value: toml_edit::value(effort.to_string()),
            },
            None => ConfigEdit::ClearPath { segments },
        };
        let segments = vec![Page::ModelPicker.path().into(), provider];
        let edit = match preference {
            Some(preference) => {
                let mut table = toml_edit::Table::new();
                table["model"] = toml_edit::value(preference.model);
                if let Some(effort) = preference.reasoning_effort {
                    table["reasoning_effort"] = toml_edit::value(effort.to_string());
                }
                ConfigEdit::SetPath {
                    segments,
                    value: toml_edit::Item::Table(table),
                }
            }
            None => ConfigEdit::ClearPath { segments },
        };
        ConfigEditsBuilder::for_config_path(self.local_settings.user_config_path.as_path())
            .with_edits([edit, plan_edit])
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
        if matches!(page, Page::Compaction | Page::Questions) {
            let edit = match (page, value) {
                (Page::Compaction, Some(raw)) => config_update::replace_config_value(
                    page.path(),
                    serde_json::json!(percentage(raw)?),
                ),
                (Page::Compaction, None) => config_update::clear_config_value(page.path()),
                (Page::Questions, Some(mode)) => {
                    config_update::replace_config_value(page.path(), serde_json::json!(mode))
                }
                _ => return Err(color_eyre::eyre::eyre!("Select a question mode.")),
            };
            let reply =
                config_update::write_config_batch(server.request_handle(), vec![edit]).await?;
            if let Some(overridden) = reply.overridden_metadata {
                color_eyre::eyre::bail!("{}", overridden.message);
            }
        } else {
            let edit = local_edit(&self.local_settings, page, value, remove)?;
            ConfigEditsBuilder::for_config_path(self.local_settings.user_config_path.as_path())
                .with_edits([edit])
                .apply()
                .await
                .map_err(|error| color_eyre::eyre::eyre!("{error:#}"))?;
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
                .subagent_model
                .clone_from(&self.local_settings.subagent_model);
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
            if page == Page::AgentReactions {
                chat.local_settings.tui.agent_reactions = resolved.tui.agent_reactions;
                chat.config_panel_tui.agent_reactions = resolved.tui.agent_reactions;
                continue;
            }
            // The terminal uses one display preference across all connected backends.
            if matches!(page, Page::InlineReasoning | Page::ReasoningStatus) {
                chat.local_settings.tui.reasoning = resolved.tui.reasoning;
                chat.config_panel_tui.reasoning = resolved.tui.reasoning;
                chat.request_redraw();
                continue;
            }
            if key.is_some_and(|id| id.backend_id != server.backend_id()) {
                continue;
            }
            chat.local_settings.adopt_fork(&resolved);
            chat.config_panel_tui.clone_from(&chat.local_settings.tui);
            if !resolved.tui.prompt_suggestions_enabled() {
                chat.clear_prompt_suggestion();
            }
        }
        if !resolved.tui.prompt_suggestions_enabled() {
            self.threads.fork.suggestions.clear();
        }
        Ok(())
    }
}

fn percentage(raw: &str) -> color_eyre::Result<u8> {
    let raw = raw.trim();
    raw.strip_suffix('%')
        .unwrap_or(raw)
        .parse::<u8>()
        .ok()
        .filter(|n| *n <= 99)
        .ok_or_else(|| color_eyre::eyre::eyre!("Enter a whole percentage from 0 to 99."))
}

fn local_edit(
    settings: &LocalSettings,
    page: Page,
    value: Option<&str>,
    remove: bool,
) -> color_eyre::Result<ConfigEdit> {
    let segments = page.path().split('.').map(str::to_owned).collect();
    let Some(text) = value.map(str::trim) else {
        return Ok(ConfigEdit::ClearPath { segments });
    };
    if text.is_empty() || text.chars().any(char::is_control) {
        color_eyre::eyre::bail!("Enter a single nonempty line.");
    }
    let value =
        match page {
            Page::AgentReactions | Page::Suggestions => toml_edit::value(text.parse::<bool>()?),
            Page::InlineReasoning => {
                serde_json::from_value::<InlineReasoningMode>(serde_json::json!(text))?;
                toml_edit::value(text)
            }
            Page::ReasoningStatus => {
                serde_json::from_value::<ReasoningStatusMode>(serde_json::json!(text))?;
                toml_edit::value(text)
            }
            Page::Hooks => {
                if !text.bytes().enumerate().all(|(i, c)| {
                    c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit())
                }) {
                    color_eyre::eyre::bail!("Enter a variable name without a value.");
                }
                let mut names = settings.tui.prompt_hooks.share_env.clone();
                if remove {
                    names.retain(|name| name != text);
                } else if !names.iter().any(|name| name == text) {
                    names.push(text.into());
                }
                toml_edit::value(names.into_iter().collect::<toml_edit::Array>())
            }
            _ => toml_edit::value(text),
        };
    Ok(ConfigEdit::SetPath { segments, value })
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
            (Page::Provider, "work"),
            (Page::SharedModel, "draft"),
            (Page::TitleModel, "title"),
            (Page::InlineReasoning, "collapse_on_completion"),
            (Page::ReasoningStatus, "hint"),
        ] {
            app.persist_fork_preference(&mut server, page, Some(value), false)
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
        assert_eq!(reopened.tui.background.provider.as_deref(), Some("work"));
        assert_eq!(reopened.tui.suggestion_model(), Some("draft"));
        assert_eq!(reopened.tui.title_model(), Some("title"));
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
        app.persist_fork_preference(&mut server, Page::TitleModel, None, false)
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
            app.chat_widget.local_settings.tui.title_model(),
            Some("draft")
        );
        Ok(())
    }
}
