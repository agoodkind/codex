//! [ag] Apply both members of a pair only after checking both catalogs.
use super::*;
use codex_config::config_toml::delegation::Pair;
use codex_config::config_toml::delegation::Target;
use codex_protocol::config_types::ModeKind;
use codex_settings::subagent::Action;
use codex_settings::subagent::Draft;
use codex_settings::subagent::Edit;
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
                self.save_delegation(server, Edit::Access(access)).await?;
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
                ui::models(draft, main, provider, models)?
            }
            Action::Save(draft) => {
                let enter = draft.enter;
                let (edit, pair) = draft.save(config)?;
                self.save_delegation(server, edit).await?;
                if let Some(mode) = enter {
                    return self.try_pair(server, mode, pair).await;
                }
                return self.show_pairs(server, None, None).await;
            }
            Action::Move(index, _) | Action::Delete(index) => {
                let to = if let Action::Move(_, to) = action {
                    Some(to)
                } else {
                    None
                };
                self.save_delegation(server, Edit::reorder(config, index, to)?)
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
        change: Edit,
    ) -> Result<()> {
        let (path, value) = change.setting()?;
        let edit = config_update::replace_config_value(path, value);
        let reply = config_update::write_config_batch(server.request_handle(), vec![edit]).await?;
        if let Some(metadata) = reply.overridden_metadata {
            return Err(eyre!(metadata.message));
        }
        change.apply(&mut self.local_settings.delegation);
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
                    .map_err(|_| {
                        eyre!(
                            "Cannot list models for {}. Check the account or choose another pair.",
                            target.provider
                        )
                    })?;
                effort = Some(ui::validate_target(target, &models)?);
                catalog
                    .catalogs
                    .insert(Some(target.provider.clone()), models, None);
            }
            let selection = ui::select_pair(
                pair.clone(),
                self.current_target(),
                self.chat_widget
                    .effective_collaboration_mode()
                    .reasoning_effort(),
                self.chat_widget.active_mode_kind(),
                previous.as_ref(),
            );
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
