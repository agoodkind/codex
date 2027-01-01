//! [ag] Apply both members of a pair only after checking both catalogs.
use super::*;
use codex_config::config_toml::delegation::Pair;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Target;
use codex_protocol::config_types::ModeKind;
use codex_protocol::protocol::MultiAgentVersion;
use codex_settings::subagent::Action;
use codex_settings::subagent::Draft;
use codex_settings::subagent::Launch;
use codex_settings::subagent::{self as ui};
use color_eyre::eyre::Result;
use color_eyre::eyre::ensure;
use color_eyre::eyre::eyre;

impl App {
    pub(super) fn open_delegation(&mut self) {
        let view = fork::view(ui::root(&self.local_settings.delegation));
        self.chat_widget.show_selection_view(view);
    }

    fn current_target(&self) -> Target {
        Target {
            provider: self.chat_widget.config_ref().model_provider_id.clone(),
            model: self.chat_widget.current_model().into(),
        }
    }

    async fn show_pairs(
        &mut self,
        server: &AppServerSession,
        enter: Option<Launch>,
        error: Option<(Pair, String)>,
    ) -> Result<()> {
        let config = &self.local_settings.delegation;
        let current = self
            .chat_widget
            .fork
            .delegation_pair
            .as_ref()
            .map(|s| &s.pair);
        let providers = provider::rpc::list_providers(&server.request_handle())
            .await
            .map_err(|e| eyre!(e))?
            .data
            .into_iter()
            .filter(AppServerSession::picker_eligible)
            .map(|p| p.id)
            .collect::<Vec<_>>();
        let mut view = ui::list(
            config,
            current,
            enter,
            self.current_target(),
            &providers,
            error.as_ref().map(|(pair, _)| pair),
        );
        if let Some((_, error)) = error {
            view.subtitle = Some(error);
        }
        self.chat_widget.show_selection_view(fork::view(view));
        Ok(())
    }

    pub(super) async fn delegation_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        let config = &self.local_settings.delegation;
        let view = match action {
            Action::List(enter) => {
                return self
                    .show_pairs(server, enter.map(Launch::Select), None)
                    .await;
            }
            Action::Access => {
                self.chat_widget.open_coordination_levels(true);
                return Ok(());
            }
            Action::Customize(global, access) => {
                self.chat_widget.open_access_checkboxes(global, access);
                return Ok(());
            }
            Action::SetAccess(access) => {
                self.save_delegation(server, "access", serde_json::to_value(access)?)
                    .await?;
                self.chat_widget.refresh_delegation_access();
                self.open_delegation();
                return Ok(());
            }
            Action::Switch(mode) if !mode.is_delegation() => {
                return self.apply_pair(server, mode, None).await;
            }
            Action::Switch(_) | Action::ImplementPlan => {
                let launch = match action {
                    Action::Switch(mode) => Launch::Select(mode),
                    _ => Launch::Implement(
                        self.chat_widget
                            .thread_id()
                            .ok_or_else(|| eyre!("Wait for the chat to start."))?,
                    ),
                };
                if let Some(pair) = config.pairs.first() {
                    return self.try_pair(server, launch, pair.clone()).await;
                }
                self.chat_widget.finish_startup_mode_switch(false);
                ui::edit(
                    Draft {
                        index: None,
                        enter: Some(launch),
                        coordinator: self.current_target(),
                        subagent: None,
                    },
                    0,
                )
            }
            Action::Apply(mode, pair) => return self.try_pair(server, mode, pair).await,
            Action::Edit(draft) => ui::edit(draft, config.pairs.len()),
            Action::Providers(draft, main) => {
                let providers = provider::rpc::list_providers(&server.request_handle())
                    .await
                    .map_err(|e| eyre!(e))?;
                let items = providers
                    .data
                    .into_iter()
                    .filter(AppServerSession::picker_eligible)
                    .map(|p| {
                        ui::item(
                            format!("{} ({})", p.name, p.id),
                            Action::Models(draft.clone(), main, p.id),
                        )
                    })
                    .collect();
                ui::menu(
                    if main {
                        "Coordinator provider"
                    } else {
                        "Subagent provider"
                    },
                    items,
                )
            }
            Action::Models(draft, main, provider) => {
                let models = server.list_provider_models(provider.clone()).await?;
                let items = models
                    .into_iter()
                    .filter(|m| {
                        m.show_in_picker
                            && m.multi_agent_version != Some(MultiAgentVersion::Disabled)
                    })
                    .map(|model| {
                        let mut draft = draft.clone();
                        let target = Target {
                            provider: provider.clone(),
                            model: model.model,
                        };
                        if main {
                            draft.coordinator = target;
                        } else {
                            draft.subagent = Some(target);
                        }
                        ui::item(model.display_name, Action::Edit(draft))
                    })
                    .collect::<Vec<_>>();
                ensure!(
                    !items.is_empty(),
                    "This account does not offer models for Delegation."
                );
                let mut menu = ui::menu("Choose model", items);
                menu.is_searchable = true;
                menu
            }
            Action::Save(draft) => {
                let pair = Pair {
                    coordinator: draft.coordinator,
                    subagent: draft
                        .subagent
                        .ok_or_else(|| eyre!("Choose a subagent model."))?,
                };
                let mut pairs = config.pairs.clone();
                if let Some(index) = draft.index {
                    *pairs
                        .get_mut(index)
                        .ok_or_else(|| eyre!("Reopen the pair list."))? = pair.clone();
                } else {
                    pairs.push(pair.clone());
                }
                self.save_delegation(server, "pairs", serde_json::to_value(pairs)?)
                    .await?;
                if let Some(mode) = draft.enter {
                    return self.try_pair(server, mode, pair).await;
                }
                return self.show_pairs(server, None, None).await;
            }
            Action::Move(index, _) | Action::Delete(index) => {
                let mut pairs = config.pairs.clone();
                ensure!(index < pairs.len(), "Reopen the pair list.");
                if let Action::Move(_, to) = action {
                    ensure!(to < pairs.len(), "Reopen the pair list.");
                    pairs.swap(index, to);
                } else {
                    pairs.remove(index);
                }
                self.save_delegation(server, "pairs", serde_json::to_value(pairs)?)
                    .await?;
                return self.show_pairs(server, None, None).await;
            }
        };
        self.chat_widget.show_selection_view(fork::view(view));
        Ok(())
    }

    pub(super) async fn save_delegation(
        &mut self,
        server: &mut AppServerSession,
        key: &str,
        value: serde_json::Value,
    ) -> Result<()> {
        let path = format!("delegation.{key}");
        let edit = if value.is_null() {
            config_update::clear_config_value(path)
        } else {
            config_update::replace_config_value(path, value.clone())
        };
        let reply = config_update::write_config_batch(server.request_handle(), vec![edit]).await?;
        if let Some(metadata) = reply.overridden_metadata {
            return Err(eyre!(metadata.message));
        }
        let settings = &mut self.local_settings.delegation;
        match key {
            "pairs" => settings.pairs = serde_json::from_value(value)?,
            "access" => settings.access = serde_json::from_value(value)?,
            _ => return Err(eyre!("Unknown Delegation setting.")),
        }
        self.reload_fork_preferences(server, Page::Subagent, None)
            .await
    }

    async fn try_pair(
        &mut self,
        server: &mut AppServerSession,
        launch: Launch,
        pair: Pair,
    ) -> Result<()> {
        let mode = match launch {
            Launch::Select(mode) => mode,
            Launch::Implement(id) => {
                ensure!(
                    self.chat_widget.thread_id() == Some(id)
                        && self.chat_widget.active_mode_kind() == ModeKind::Plan
                        && !self.chat_widget.is_user_turn_pending_or_running(),
                    "Return to the idle Plan chat before implementing."
                );
                self.chat_widget.coordination_choice()
            }
        };
        if let Err(error) = self.apply_pair(server, mode, Some(pair.clone())).await {
            self.chat_widget.finish_startup_mode_switch(false);
            self.show_pairs(server, Some(launch), Some((pair, error.to_string())))
                .await?;
        } else if matches!(launch, Launch::Implement(_)) {
            self.chat_widget.implement_with_subagents();
        }
        Ok(())
    }

    async fn apply_pair(
        &mut self,
        server: &mut AppServerSession,
        mode: ModeKind,
        pair: Option<Pair>,
    ) -> Result<()> {
        ensure!(
            self.chat_widget.thread_id().is_some()
                && self.active_thread_id() == self.chat_widget.thread_id(),
            "Wait for the chat to start."
        );
        let previous = self.chat_widget.fork.delegation_pair.clone();
        let mode = mode.with_pair(pair.as_ref().map(Pair::key));
        let catalog = self.chat_widget.model_catalog();
        let mask = crate::collaboration_modes::mask_for_kind(&catalog, mode)
            .ok_or_else(|| eyre!("This server does not offer this mode."))?;
        let mut next = self
            .chat_widget
            .effective_collaboration_mode()
            .apply_mask(&mask);
        let (target, effort, selection) = if let Some(pair) = pair {
            let mut effort = None;
            for target in [&pair.subagent, &pair.coordinator] {
                if !server.uses_remote_workspace()
                    && let Some(info) = self
                        .chat_widget
                        .config_ref()
                        .model_providers
                        .get(&target.provider)
                {
                    info.api_key().map_err(|_| {
                        eyre!("{} needs credentials. Edit this pair.", target.provider)
                    })?;
                }
                let models = server
                    .list_provider_models(target.provider.clone())
                    .await
                    .map_err(|_| eyre!("Cannot list models for {}. Check the account or choose another pair.", target.provider))?;
                let preset = models
                    .iter()
                    .find(|p| {
                        p.model == target.model
                            && p.show_in_picker
                            && p.multi_agent_version != Some(MultiAgentVersion::Disabled)
                    })
                    .ok_or_else(|| {
                        eyre!("{} is unavailable. Edit this pair.", ui::label(target))
                    })?;
                effort = Some(preset.default_reasoning_effort.clone());
                catalog
                    .catalogs
                    .insert(Some(target.provider.clone()), models, None);
            }
            let mut selection = Selection {
                pair: pair.clone(),
                previous: self.current_target(),
                effort: self
                    .chat_widget
                    .effective_collaboration_mode()
                    .reasoning_effort(),
            };
            if self.chat_widget.active_mode_kind().is_delegation()
                && let Some(old) = &previous
            {
                selection.previous = old.previous.clone();
                selection.effort = old.effort.clone();
            }
            (pair.coordinator, effort, Some(selection))
        } else {
            let Some(old) = &previous else {
                self.chat_widget.set_collaboration_mask_direct(mask);
                return Ok(());
            };
            (old.previous.clone(), old.effort.clone(), None)
        };
        next.settings.model = target.model.clone();
        next.settings.reasoning_effort = effort.clone();
        let provider =
            (self.current_target().provider != target.provider).then_some(target.provider.clone());
        let mut params = self
            .provider_model_setting_update_params(target.model.clone(), provider.as_ref())
            .ok_or_else(|| eyre!("Wait for the chat to start."))?;
        params.model_provider = provider;
        params.effort = effort;
        params.collaboration_mode = Some(next.clone());

        let running = self.chat_widget.switching_active_model();
        let accepted = if running {
            self.switch_active_model(server, params).await.is_some()
        } else {
            self.send_model_settings_update(server, params).await
        };
        if !accepted {
            return Err(eyre!("Codex could not switch models."));
        }
        self.chat_widget.change_model_provider(&target.provider);
        self.model_catalog = self.chat_widget.model_catalog();
        self.chat_widget.set_effective_collaboration_mode(next);
        self.chat_widget.remember_pair(selection);
        self.chat_widget.finish_startup_mode_switch(true);
        Ok(())
    }
}
