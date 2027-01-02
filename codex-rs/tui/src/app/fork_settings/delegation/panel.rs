//! [ag] Edit the proposed team and permissions before entering Delegation.
use super::*;
use codex_config::config_toml::delegation::Access;
use codex_settings::subagent::panel::ALL_CHATS_START;
use codex_settings::subagent::panel::Origin;
use codex_settings::subagent::panel::Panel;
use codex_settings::subagent::panel::Tools;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;

impl App {
    fn panel(&self) -> Result<&Panel> {
        self.chat_widget
            .fork
            .delegation_panel
            .as_deref()
            .ok_or_else(|| eyre!("Open /delegation in this chat."))
    }

    fn show_panel(&mut self, selected: Option<usize>, error: Option<String>) -> Result<()> {
        let config = self.local_settings.delegation.normalized();
        let mode = self.chat_widget.active_mode_kind();
        let mut view = self
            .panel()?
            .menu(&config, &self.team_labels(), mode, selected);
        show_menu_error(&mut view, error);
        self.chat_widget
            .show_selection_view(fork::delegation_view(view));
        Ok(())
    }

    pub(super) fn show_switch_teams(
        &mut self,
        menu: codex_settings::Menu,
        teams: &[Team],
        labels: &ui::TeamLabels,
    ) {
        let title = menu.title.clone();
        let mut view = fork::delegation_view(menu);
        let current_provider = &self.chat_widget.config_ref().model_provider_id;
        for (item, team) in view.items.iter_mut().zip(teams) {
            let provider = &team.coordinator.provider;
            if provider == current_provider {
                continue;
            }
            let provider = labels.providers.get(provider).unwrap_or(provider);
            let name = ui::team_label(team, labels);
            let subtitle = format!(
                "Switching to {name} shares this chat’s history with {provider}. Running agents finish their tasks."
            );
            item.selected_header = Some(Box::new(
                Paragraph::new(vec![
                    Line::from(title.clone().bold()),
                    Line::styled(subtitle, crate::style::secondary_text_style()),
                ])
                .wrap(Wrap { trim: false }),
            ));
        }
        self.chat_widget.show_selection_view(view);
    }

    pub(super) fn start_panel(&mut self, origin: Origin, selected: Option<usize>) -> Result<()> {
        let config = &self.local_settings.delegation;
        let active = self.chat_widget.active_mode_kind();
        let team = if active.is_delegation() {
            Ok(self
                .active_team_selection()
                .map(|selection| selection.team.clone())
                .or_else(|| active.pair_key().and_then(|key| config.team_by_key(key))))
        } else {
            config.preferred_team(&self.delegation_origin())
        };
        let (team, error) = match team {
            Ok(team) => (team, None),
            Err(error) => (None, Some(error)),
        };
        let access = active
            .coordination()
            .or_else(|| self.chat_widget.coordination_choice().coordination())
            .unwrap_or(config.access);
        self.chat_widget.fork.delegation_panel = Some(Box::new(Panel {
            origin,
            team,
            inherit_team: !active.is_delegation(),
            access,
            inherit: self.chat_widget.inherits_delegation(),
        }));
        self.show_panel(selected, error)
    }

    pub(super) fn return_to_delegation_settings(&mut self, row: usize) -> Result<()> {
        let selected = (!self.local_settings.delegation.normalized().teams.is_empty())
            .then_some(ALL_CHATS_START + row);
        if self.chat_widget.fork.delegation_panel.is_some() {
            self.show_panel(selected, None)
        } else {
            self.start_panel(Origin::Chat, selected)
        }
    }

    pub(super) fn refresh_panel_team(&mut self) -> Result<()> {
        if self.chat_widget.active_mode_kind().is_delegation() {
            return Ok(());
        }
        let Some(panel) = self.chat_widget.fork.delegation_panel.as_deref() else {
            return Ok(());
        };
        let config = &self.local_settings.delegation;
        let team = if panel.inherit_team {
            config
                .preferred_team(&self.delegation_origin())
                .map_err(|error| eyre!(error))?
        } else {
            panel.team.as_ref().and_then(|selected| {
                config
                    .normalized()
                    .teams
                    .into_iter()
                    .find(|team| team.id == selected.id)
            })
        };
        if let Some(panel) = &mut self.chat_widget.fork.delegation_panel {
            panel.team = team;
        }
        Ok(())
    }

    pub(super) fn refresh_panel_access(&mut self) {
        let access = self.local_settings.delegation.access;
        if let Some(panel) = &mut self.chat_widget.fork.delegation_panel
            && panel.inherit
        {
            panel.access = access;
        }
    }

    fn set_panel_access(&mut self, access: Access, inherit: bool) -> Result<()> {
        let panel = self
            .chat_widget
            .fork
            .delegation_panel
            .as_deref_mut()
            .ok_or_else(|| eyre!("Open /delegation in this chat."))?;
        panel.access = access;
        panel.inherit = inherit;
        if self.chat_widget.active_mode_kind().is_delegation() {
            let mask = crate::collaboration_modes::mask_for_kind(
                &self.chat_widget.model_catalog(),
                access.mode(),
            )
            .ok_or_else(|| eyre!("This server does not offer Delegation."))?;
            self.chat_widget.remember_coordination(if inherit {
                ModeKind::Default
            } else {
                access.mode()
            });
            self.chat_widget.set_collaboration_mask_direct(mask);
        }
        Ok(())
    }

    pub(super) async fn select_panel_team(
        &mut self,
        server: &mut AppServerSession,
        team: Team,
    ) -> Result<()> {
        let active = self.chat_widget.active_mode_kind().is_delegation();
        if active
            && let Err(error) = self
                .apply_team(server, self.panel()?.access.mode(), Some(team.clone()))
                .await
        {
            return self.show_panel(Some(0), Some(error.to_string()));
        }
        if let Some(panel) = &mut self.chat_widget.fork.delegation_panel {
            panel.team = Some(team);
            panel.inherit_team = false;
        }
        self.show_panel(None, None)
    }

    pub(super) async fn panel_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        match action {
            Action::Panel => self.start_panel(Origin::Chat, None)?,
            Action::PanelFromModel => self.start_panel(Origin::Model, None)?,
            Action::ReturnToPanel(row) => {
                if self.chat_widget.fork.delegation_panel.is_some() {
                    self.show_panel(Some(row), None)?;
                }
            }
            Action::PanelTeam => {
                let panel = self.panel()?;
                let index = self
                    .local_settings
                    .delegation
                    .normalized()
                    .teams
                    .iter()
                    .position(|candidate| {
                        panel
                            .team
                            .as_ref()
                            .is_some_and(|team| team.id == candidate.id)
                    })
                    .unwrap_or_default();
                self.show_agent_teams(server, TeamList::Chat(panel.access.mode()), index, None)
                    .await;
            }
            Action::PanelActivate => {
                let panel = self.panel()?;
                let Some(team) = panel.team.clone() else {
                    return self.show_panel(Some(0), Some("Choose a team first.".into()));
                };
                let access = panel.access;
                let inherit = panel.inherit;
                let origin = panel.origin;
                if let Err(error) = self.apply_team(server, access.mode(), Some(team)).await {
                    return self.show_panel(Some(0), Some(error.to_string()));
                }
                self.chat_widget.remember_coordination(if inherit {
                    ModeKind::Default
                } else {
                    access.mode()
                });
                self.chat_widget.fork.delegation_panel = None;
                if matches!(origin, Origin::Config) {
                    self.chat_widget
                        .dismiss_provider_view(crate::config_panel::CONFIG_VIEW_ID);
                }
            }
            Action::PanelCancel => {
                if self
                    .chat_widget
                    .fork
                    .delegation_panel
                    .take()
                    .is_some_and(|panel| matches!(panel.origin, Origin::Model))
                {
                    self.chat_widget.open_model_command_popup();
                }
            }
            Action::PanelExit => {
                let origin = self.panel()?.origin;
                if let Err(error) = self.apply_team(server, ModeKind::Default, None).await {
                    return self.show_panel(None, Some(error.to_string()));
                }
                self.chat_widget.fork.delegation_panel = None;
                if matches!(origin, Origin::Config) {
                    self.chat_widget
                        .dismiss_provider_view(crate::config_panel::CONFIG_VIEW_ID);
                }
            }
            Action::PanelSetup(list) => {
                self.chat_widget.fork.setup_origin = Some(Box::new(list));
                self.team_setup_step(server, ui::setup::Step::Start(String::new()));
            }
            Action::PanelLevel => self.chat_widget.open_coordination_levels(false),
            Action::PickPanelLevel(level) => {
                let current = self.panel()?.access;
                let access = if current.level == level {
                    current
                } else {
                    level.suggested()
                };
                self.set_panel_access(access, false)?;
                self.show_panel(Some(1), None)?;
            }
            Action::PanelDefault => {
                self.set_panel_access(self.local_settings.delegation.access, true)?;
                self.show_panel(Some(1), None)?;
            }
            Action::PanelTools => {
                let access = self.panel()?.access;
                self.chat_widget.open_access_checkboxes(false, access);
            }
            Action::Customize(global, access) => {
                if global && access != self.local_settings.delegation.access {
                    if let Err(error) = self.save_delegation_access(server, access).await {
                        self.chat_widget.open_coordination_levels(true);
                        return Err(error);
                    }
                }
                self.chat_widget.open_access_checkboxes(global, access);
            }
            Action::ToolsToggle(index, on) => {
                let Some(mut tools) = self.chat_widget.fork.delegation_tools.take() else {
                    return Ok(());
                };
                let next = tools.toggle(index, on);
                let result = match &tools.scope {
                    Tools::Chat => self.set_panel_access(next, false),
                    Tools::Plan(..) => Ok(()),
                    Tools::Global | Tools::Setup(..) => {
                        self.save_delegation_access(server, next).await
                    }
                };
                if let Err(error) = result {
                    self.chat_widget.dismiss_provider_view("delegation-tools");
                    self.chat_widget.show_access(
                        tools.scope,
                        tools.access,
                        Some(error.to_string()),
                    );
                } else {
                    tools.access = next;
                    self.chat_widget.fork.delegation_tools = Some(tools);
                }
            }
            Action::ToolsBack => {
                let Some(tools) = self.chat_widget.fork.delegation_tools.take() else {
                    return Ok(());
                };
                match tools.scope {
                    Tools::Chat => self.show_panel(Some(2), None)?,
                    Tools::Global => self.chat_widget.open_coordination_levels(true),
                    Tools::Setup(team, level) => {
                        self.chat_widget.open_setup_coordination(team, level)
                    }
                    Tools::Plan(thread, team) => {
                        self.check_plan_chat(thread)?;
                        let view =
                            ui::plan(thread, team, Some(tools.access), &self.team_labels(), 2);
                        self.chat_widget
                            .show_selection_view(fork::delegation_view(view));
                    }
                }
            }
            _ => unreachable!("delegation panel action"),
        }
        Ok(())
    }
}
