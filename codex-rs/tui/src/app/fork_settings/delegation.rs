//! [ag] Apply an agent team after validating every member.
mod after_setup;
mod editor;
mod inference;
mod setup;
pub(crate) use setup::TeamSetup;
mod panel;
mod preferences;
#[cfg(test)]
mod tests;

use super::*;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Team;
use codex_config::config_toml::delegation::TeamTarget;
use codex_protocol::ThreadId;
use codex_protocol::config_types::ModeKind;
use codex_protocol::openai_models::ModelPreset;
use codex_protocol::openai_models::ReasoningEffort;
use codex_settings::subagent::Action;
use codex_settings::subagent::Draft;
use codex_settings::subagent::TeamList;
use codex_settings::subagent::{self as ui};
use color_eyre::eyre::Result;
use color_eyre::eyre::ensure;
use color_eyre::eyre::eyre;
use std::collections::BTreeMap;

impl App {
    pub(super) fn open_delegation(&mut self) {
        if let Err(error) = self.start_panel(ui::panel::Origin::Config, None) {
            self.chat_widget.add_error_message(error.to_string());
        }
    }

    fn current_team_target(&self) -> TeamTarget {
        TeamTarget {
            provider: self.chat_widget.config_ref().model_provider_id.clone(),
            model: self.chat_widget.current_model().into(),
            reasoning_effort: self
                .chat_widget
                .effective_collaboration_mode()
                .reasoning_effort(),
        }
    }

    fn delegation_origin(&self) -> String {
        self.active_team_selection().map_or_else(
            || self.chat_widget.config_ref().model_provider_id.clone(),
            |selection| selection.previous.provider.clone(),
        )
    }

    fn active_team_selection(&self) -> Option<&Selection> {
        self.chat_widget
            .fork
            .delegation_pair
            .as_deref()
            .filter(|selection| {
                self.chat_widget.active_mode_kind().pair_key() == Some(selection.team.key())
            })
    }

    async fn delegation_providers(
        &self,
        server: &AppServerSession,
        config: &Delegation,
    ) -> (ui::ProviderNames, Option<String>) {
        let (mut providers, error) =
            match provider::rpc::list_providers(&server.request_handle()).await {
                Ok(page) => (
                    page.data
                        .into_iter()
                        .map(|provider| {
                            let name = match (provider.group, provider.account) {
                                (Some(group), Some(account))
                                    if !group.trim().is_empty() && !account.trim().is_empty() =>
                                {
                                    format!("{} ({})", group.trim(), account.trim())
                                }
                                _ => provider.name,
                            };
                            (provider.id, name)
                        })
                        .collect::<ui::ProviderNames>(),
                    None,
                ),
                Err(error) => (
                    ui::ProviderNames::new(),
                    Some(format!("Could not load provider names. {error}")),
                ),
            };
        for id in config.provider_overrides.keys() {
            providers.entry(id.clone()).or_insert_with(|| id.clone());
        }
        (providers, error)
    }

    async fn delegation_labels(
        &self,
        server: &AppServerSession,
        config: &Delegation,
    ) -> (ui::TeamLabels, Option<String>) {
        let (providers, error) = self.delegation_providers(server, config).await;
        (self.catalog_labels(config, providers), error)
    }

    fn team_labels(&self) -> ui::TeamLabels {
        self.catalog_labels(
            &self.local_settings.delegation.normalized(),
            Default::default(),
        )
    }

    fn catalog_labels(&self, config: &Delegation, providers: ui::ProviderNames) -> ui::TeamLabels {
        let catalog = self.chat_widget.model_catalog();
        let mut ids = providers
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        ids.insert(self.chat_widget.config_ref().model_provider_id.clone());
        for team in &config.teams {
            ids.insert(team.coordinator.provider.clone());
            ids.extend(
                team.subagents
                    .iter()
                    .map(|member| member.target.provider.clone()),
            );
        }
        let models = ids
            .into_iter()
            .map(|id| {
                let cached = catalog.catalogs.models(&Some(id.clone()));
                let current = if catalog.provider() == Some(id.as_str()) {
                    catalog.models()
                } else {
                    &[]
                };
                let draft = self.chat_widget.team_model_catalog(&id).unwrap_or_default();
                let models = cached
                    .iter()
                    .chain(current)
                    .chain(draft)
                    .filter(|preset| !preset.display_name.trim().is_empty())
                    .map(|preset| (preset.model.clone(), preset.display_name.clone()))
                    .collect();
                (id, models)
            })
            .collect();
        ui::TeamLabels { providers, models }
    }

    async fn show_agent_teams(
        &mut self,
        server: &AppServerSession,
        list: TeamList,
        selected: usize,
        error: Option<String>,
    ) {
        let config = self.local_settings.delegation.normalized();
        let (labels, provider_error) = self.delegation_labels(server, &config).await;
        let current = match &list {
            TeamList::Settings => None,
            TeamList::Chat(_) => self.chat_widget.fork.delegation_panel.as_ref().map_or_else(
                || {
                    self.active_team_selection()
                        .map(|selection| &selection.team)
                },
                |panel| panel.team.as_ref(),
            ),
            TeamList::Plan(_, team, _) => team.as_ref(),
            _ => unreachable!("preference screens have their own menus"),
        };
        let active = self.chat_widget.active_mode_kind().is_delegation();
        let mut view = ui::list(&config, current, list.clone(), &labels, selected, active);
        let chat_teams = matches!(&list, TeamList::Chat(_));
        let from_panel = self.chat_widget.fork.delegation_panel.is_some();
        if chat_teams && !from_panel {
            self.chat_widget.prepare_delegation_entry(&mut view);
        }
        if let Some(error) = error.or(provider_error) {
            show_menu_error(&mut view, Some(error));
            if let TeamList::Chat(_) = list
                && let Some(team) = config.teams.get(selected)
            {
                let index = view.items.len() - 1;
                view.items.insert(
                    index,
                    ui::item(
                        "Edit Team",
                        Action::Edit(
                            Draft {
                                team: team.clone(),
                                original: Some(team.clone()),
                                list,
                                list_index: selected,
                            },
                            0,
                        ),
                    ),
                );
            }
        } else if active && chat_teams && from_panel {
            self.show_switch_teams(view, &config.teams, &labels);
            return;
        }
        self.chat_widget.show_team_list(view);
    }

    pub(super) async fn delegation_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        let selected_plan_row = usize::from(matches!(
            action,
            Action::PlanMenu(..) | Action::ReturnToPlan(..)
        ));
        match action {
            Action::Close => {}
            Action::Setup(step) => self.team_setup_step(server, step),
            Action::SetupAccess(..) | Action::SetupDone(_) | Action::SetupLevels(..) => {
                self.after_setup_action(server, action).await?;
            }
            Action::Root(selected) => self.return_to_delegation_settings(selected)?,
            Action::List(mode) => {
                let list = mode.map_or(TeamList::Settings, TeamList::Chat);
                let config = self.local_settings.delegation.normalized();
                let selected = mode
                    .and_then(|_| self.chat_widget.fork.delegation_pair.as_ref())
                    .and_then(|current| {
                        config
                            .teams
                            .iter()
                            .position(|team| team.id == current.team.id)
                    })
                    .unwrap_or_default();
                self.show_agent_teams(server, list, selected, None).await;
            }
            Action::Teams(list, selected) => {
                let selected = match &list {
                    TeamList::Plan(_, Some(team), _) if selected == 0 => self
                        .local_settings
                        .delegation
                        .normalized()
                        .teams
                        .iter()
                        .position(|candidate| candidate.id == team.id)
                        .unwrap_or_default(),
                    _ => selected,
                };
                self.show_agent_teams(server, list, selected, None).await;
            }
            Action::Access => self.chat_widget.open_coordination_levels(true),
            Action::Panel
            | Action::PanelFromModel
            | Action::ReturnToPanel(_)
            | Action::PanelTools
            | Action::PanelLevel
            | Action::PanelDefault
            | Action::PanelCancel
            | Action::PanelTeam
            | Action::PickPanelLevel(_)
            | Action::PanelExit
            | Action::PanelSetup(_)
            | Action::PanelActivate
            | Action::Customize(..)
            | Action::ToolsBack
            | Action::ToolsToggle(..) => {
                Box::pin(self.panel_action(server, action)).await?;
            }
            Action::Switch(mode) if !mode.is_delegation() => {
                self.apply_team(server, mode, None).await?
            }
            Action::Switch(mode) => {
                let selected = self
                    .local_settings
                    .delegation
                    .preferred_team(&self.delegation_origin());
                let result = match selected {
                    Ok(Some(team)) => self.apply_team(server, mode, Some(team)).await,
                    Ok(None) => Err(eyre!("Choose a team first.")),
                    Err(error) => Err(eyre!(error)),
                };
                if let Err(error) = result {
                    self.chat_widget.finish_startup_mode_switch(false);
                    if let Some(mask) = crate::collaboration_modes::default_mode_mask(
                        &self.chat_widget.model_catalog(),
                    ) {
                        self.chat_widget.set_collaboration_mask_direct(mask);
                    }
                    self.chat_widget
                        .add_error_message(format!("{error} Use /delegation to choose a team."));
                }
            }
            Action::Apply(_, team) if self.chat_widget.fork.delegation_panel.is_some() => {
                Box::pin(self.select_panel_team(server, team)).await?;
            }
            Action::Apply(mode, team) => self.try_chat_team(server, mode, team).await,
            Action::ImplementPlan => {
                let thread = self
                    .chat_widget
                    .thread_id()
                    .ok_or_else(|| eyre!("Wait for the chat to start."))?;
                self.check_plan_chat(thread)?;
                let preferred = self
                    .local_settings
                    .delegation
                    .preferred_team(&self.delegation_origin());
                let (team, error) = match preferred {
                    Ok(team) => (team, None),
                    Err(error) => (None, Some(error)),
                };
                let mut view = ui::plan(thread, team, None, &self.team_labels(), 0);
                show_menu_error(&mut view, error);
                self.chat_widget
                    .show_selection_view(fork::delegation_view(view));
            }
            Action::PlanMenu(thread, team, access)
            | Action::ReturnToPlan(thread, team, access)
            | Action::ReturnToPlanTeams(thread, team, access) => {
                self.check_plan_chat(thread)?;
                let view = ui::plan(thread, team, access, &self.team_labels(), selected_plan_row);
                self.chat_widget
                    .show_selection_view(fork::delegation_view(view));
            }
            Action::ReopenPlan(thread) => {
                self.check_plan_chat(thread)?;
                self.chat_widget.reopen_plan_implementation();
            }
            Action::ChoosePlanAccess(thread, team, access) => {
                self.check_plan_chat(thread)?;
                self.chat_widget
                    .open_plan_coordination(thread, team, access);
            }
            Action::PlanAccess(thread, team, access) => {
                self.check_plan_chat(thread)?;
                self.chat_widget
                    .open_plan_access_checkboxes(thread, team, access);
            }
            Action::LaunchPlan(thread, team, access) => {
                self.check_plan_chat(thread)?;
                match self
                    .apply_team(server, access.mode(), Some(team.clone()))
                    .await
                {
                    Ok(()) => {
                        self.chat_widget.remember_coordination(access.mode());
                        self.chat_widget.implement_with_subagents();
                    }
                    Err(error) => {
                        let mut view = ui::plan(
                            thread,
                            Some(team.clone()),
                            Some(access),
                            &self.team_labels(),
                            3,
                        );
                        let config = self.local_settings.delegation.normalized();
                        if let Some(index) =
                            config.teams.iter().position(|saved| saved.id == team.id)
                        {
                            let back = view.items.len() - 1;
                            view.items.insert(
                                back,
                                ui::item(
                                    "Edit Team",
                                    Action::Edit(
                                        Draft {
                                            team: config.teams[index].clone(),
                                            original: Some(config.teams[index].clone()),
                                            list: TeamList::Plan(thread, Some(team), Some(access)),
                                            list_index: index,
                                        },
                                        0,
                                    ),
                                ),
                            );
                        }
                        show_menu_error(&mut view, Some(error.to_string()));
                        self.chat_widget
                            .show_selection_view(fork::delegation_view(view));
                    }
                }
            }
            Action::GlobalDefault
            | Action::ProviderOverrides(_)
            | Action::ProviderOverride(..)
            | Action::SetGlobalDefault(_)
            | Action::SetProviderOverride(..) => {
                self.delegation_preference_action(server, action).await?;
            }
            action => self.delegation_editor_action(server, action).await?,
        }
        Ok(())
    }

    fn check_plan_chat(&self, thread: ThreadId) -> Result<()> {
        ensure!(
            self.chat_widget.thread_id() == Some(thread)
                && self.active_thread_id() == Some(thread)
                && self.chat_widget.active_mode_kind() == ModeKind::Plan
                && !self.chat_widget.is_user_turn_pending_or_running(),
            "Return to the idle Plan chat before implementing."
        );
        Ok(())
    }

    async fn try_chat_team(&mut self, server: &mut AppServerSession, mode: ModeKind, team: Team) {
        if let Err(error) = self.apply_team(server, mode, Some(team.clone())).await {
            self.chat_widget.finish_startup_mode_switch(false);
            let config = self.local_settings.delegation.normalized();
            let selected = config
                .teams
                .iter()
                .position(|saved| saved.id == team.id)
                .unwrap_or_default();
            self.show_agent_teams(
                server,
                TeamList::Chat(mode),
                selected,
                Some(error.to_string()),
            )
            .await;
        }
    }

    async fn apply_team(
        &mut self,
        server: &mut AppServerSession,
        mode: ModeKind,
        team: Option<Team>,
    ) -> Result<()> {
        ensure!(
            self.chat_widget.thread_id().is_some()
                && self.active_thread_id() == self.chat_widget.thread_id(),
            "Wait for the chat to start."
        );
        let previous = self.active_team_selection().cloned();
        let mode = mode.with_pair(team.as_ref().map(Team::key));
        let catalog = self.chat_widget.model_catalog();
        let mask = crate::collaboration_modes::mask_for_kind(&catalog, mode)
            .ok_or_else(|| eyre!("This server does not offer this mode."))?;
        let mut next = self
            .chat_widget
            .effective_collaboration_mode()
            .apply_mask(&mask);
        let (target, selection) = if let Some(team) = team {
            let config = self.local_settings.delegation.normalized();
            ensure!(
                config.teams.contains(&team),
                "The saved team changed. Select the team again."
            );
            let (effort, models) = Self::validate_team_models(server, &team).await?;
            for (provider, models) in models {
                catalog.catalogs.insert(Some(provider), models, None);
            }
            let target = TeamTarget {
                reasoning_effort: effort,
                ..team.coordinator.clone()
            };
            let selection = ui::select_team(team, self.current_team_target(), previous);
            (target, Some(selection))
        } else {
            let Some(old) = previous else {
                self.chat_widget.set_collaboration_mask_direct(mask);
                return Ok(());
            };
            (
                TeamTarget {
                    provider: old.previous.provider,
                    model: old.previous.model,
                    reasoning_effort: old.effort,
                },
                None,
            )
        };
        next.settings.model = target.model.clone();
        next.settings.reasoning_effort = target.reasoning_effort.clone();
        let provider = (self.chat_widget.config_ref().model_provider_id != target.provider)
            .then_some(target.provider.clone());
        let mut params = self
            .provider_model_setting_update_params(target.model, provider.as_ref())
            .ok_or_else(|| eyre!("Wait for the chat to start."))?;
        if params.permissions.is_some() && self.reject_pending_permission_change() {
            return Err(eyre!(
                "Wait for the permission change to finish before switching modes."
            ));
        }
        let provider_changed = provider.is_some();
        if provider_changed {
            params.service_tier = Some(None);
        }
        params.model_provider = provider;
        params.effort = target.reasoning_effort;
        params.collaboration_mode = Some(next.clone());

        let accepted = if self.chat_widget.switching_active_model() {
            self.switch_active_model(server, params).await.is_some()
        } else {
            self.send_model_settings_update(server, params).await
        };
        ensure!(accepted, "Codex could not switch models.");
        self.chat_widget.change_model_provider(&target.provider);
        if provider_changed {
            self.chat_widget.set_service_tier(None);
            self.sync_active_thread_service_tier_to_cached_session()
                .await;
        }
        self.model_catalog = self.chat_widget.model_catalog();
        self.chat_widget.set_effective_collaboration_mode(next);
        self.chat_widget.remember_pair(selection);
        self.chat_widget.finish_startup_mode_switch(true);
        Ok(())
    }

    async fn validate_team_models(
        server: &AppServerSession,
        team: &Team,
    ) -> Result<(Option<ReasoningEffort>, BTreeMap<String, Vec<ModelPreset>>)> {
        Delegation {
            teams: vec![team.clone()],
            ..Default::default()
        }
        .validate_teams()
        .map_err(|error| eyre!(error))?;
        let mut catalogs = BTreeMap::new();
        let mut coordinator_effort = None;
        for (index, target) in std::iter::once(&team.coordinator)
            .chain(team.subagents.iter().map(|member| &member.target))
            .enumerate()
        {
            let models = match catalogs.entry(target.provider.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    // The app server checks credentials when it lists models. A local daemon
                    // can have a provider key that the attached terminal does not have.
                    let models = server
                        .list_provider_models(target.provider.clone())
                        .await
                        .map_err(|_| {
                            eyre!(
                                "Codex could not load models for {}. Check the provider account or choose another team.",
                                target.provider
                            )
                        })?;
                    entry.insert(models)
                }
            };
            let effort = ui::validate_target(target, models)?;
            if index == 0 {
                coordinator_effort = effort;
            }
        }
        Ok((coordinator_effort, catalogs))
    }
}

fn show_menu_error(view: &mut codex_settings::Menu, error: Option<String>) {
    if let Some(error) = error {
        view.subtitle = Some(match view.subtitle.take() {
            Some(subtitle) => format!("{error}\n{subtitle}"),
            None => error,
        });
    }
}
