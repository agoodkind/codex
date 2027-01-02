use super::*;
use codex_config::config_toml::delegation::Access;

impl App {
    pub(super) async fn delegation_preference_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        let mut config = self.local_settings.delegation.normalized();
        let (labels, error) = self.delegation_labels(server, &config).await;
        let mut view = match action {
            Action::GlobalDefault => ui::choose_preference(&config, None, &labels),
            Action::ProviderOverrides(index) => ui::provider_overrides(&config, &labels, index),
            Action::ProviderOverride(provider, index) => {
                ui::choose_preference(&config, Some((&provider, index)), &labels)
            }
            Action::SetGlobalDefault(id) => {
                config.default_team = Some(id);
                let result = self.save_team_preferences(server, config).await;
                self.return_to_delegation_settings(1)?;
                return result;
            }
            Action::SetProviderOverride(provider, index, team) => {
                if let Some(team) = team {
                    config.provider_overrides.insert(provider, team);
                } else {
                    config.provider_overrides.remove(&provider);
                }
                self.save_team_preferences(server, config).await?;
                let config = self.local_settings.delegation.normalized();
                ui::provider_overrides(&config, &labels, index)
            }
            _ => unreachable!("agent team preference action"),
        };
        show_menu_error(&mut view, error);
        self.chat_widget
            .show_selection_view(fork::delegation_view(view));
        Ok(())
    }

    async fn checked_delegation(
        &mut self,
        server: &mut AppServerSession,
    ) -> Result<(Delegation, Option<String>)> {
        let handle = server.request_handle();
        let response =
            config_update::read_effective_config_with_optional_layers(&handle, None, true).await?;
        let current = response
            .config
            .additional
            .get("delegation")
            .cloned()
            .map(serde_json::from_value::<Delegation>)
            .transpose()?
            .unwrap_or_default();
        if current.normalized() != self.local_settings.delegation.normalized() {
            let access_changed = current.access != self.local_settings.delegation.access;
            self.local_settings.delegation = current;
            self.reload_fork_preferences(server, Page::Subagent, None)
                .await?;
            self.refresh_panel_team()?;
            if access_changed {
                self.refresh_panel_access();
                self.chat_widget.refresh_delegation_access();
            }
            return Err(eyre!(
                "Delegation settings changed in another client. Review the latest settings and try again."
            ));
        }
        let version = response
            .layers
            .as_deref()
            .unwrap_or_default()
            .iter()
            .find(|layer| layer["name"]["type"] == "user")
            .and_then(|layer| layer["version"].as_str())
            .map(str::to_owned);
        Ok((current, version))
    }

    pub(super) async fn save_team_preferences(
        &mut self,
        server: &mut AppServerSession,
        config: Delegation,
    ) -> Result<()> {
        config.validate_teams().map_err(|error| eyre!(error))?;
        let (current, version) = self.checked_delegation(server).await?;
        let handle = server.request_handle();
        let mut edits = vec![
            config_update::replace_config_value(
                "delegation.teams",
                serde_json::to_value(&config.teams)?,
            ),
            config_update::replace_config_value(
                "delegation.default_team",
                serde_json::to_value(&config.default_team)?,
            ),
            config_update::replace_config_value(
                "delegation.provider_overrides",
                serde_json::to_value(&config.provider_overrides)?,
            ),
        ];
        if !current.pairs.is_empty() {
            edits.push(config_update::clear_config_value("delegation.pairs"));
        }
        let reply = config_update::write_config_batch_at_version(handle, edits, version).await?;
        if let Some(metadata) = reply.overridden_metadata {
            return Err(eyre!(metadata.message));
        }
        self.local_settings.delegation = config;
        self.reload_fork_preferences(server, Page::Subagent, None)
            .await?;
        self.refresh_panel_team()?;
        self.chat_widget.refresh_config_panel(None);
        Ok(())
    }

    pub(in crate::app::fork_settings) async fn save_delegation_access(
        &mut self,
        server: &mut AppServerSession,
        access: Access,
    ) -> Result<()> {
        let (_, version) = self.checked_delegation(server).await?;
        let edits = vec![config_update::replace_config_value(
            "delegation.access",
            serde_json::to_value(access)?,
        )];
        let reply =
            config_update::write_config_batch_at_version(server.request_handle(), edits, version)
                .await?;
        if let Some(metadata) = reply.overridden_metadata {
            return Err(eyre!(metadata.message));
        }
        self.local_settings.delegation.access = access;
        self.reload_fork_preferences(server, Page::Subagent, None)
            .await?;
        self.refresh_panel_access();
        self.chat_widget.refresh_delegation_access();
        Ok(())
    }
}
