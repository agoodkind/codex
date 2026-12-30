//! [ag] Resolve each operation against the owning host and thread.
use super::*;
use codex_app_server_protocol::McpManageAction as Action;
use codex_app_server_protocol::McpManageParams;
use codex_app_server_protocol::McpManageResponse;
use codex_app_server_protocol::McpManageTarget;
use codex_app_server_protocol::McpManagedServer;
use codex_config::types::McpServerTransportConfig;
use codex_config::types::OAuthCredentialsStoreMode;
use codex_core::config::Config;
use codex_core::config::edit::ConfigEdit;
use codex_core::config::edit::ConfigEditsBuilder;
use codex_core::config::mcp_preferences as preferences;
use std::hash::BuildHasher;
use std::hash::RandomState;
use std::sync::LazyLock;

fn key(target: &McpManageTarget) -> McpServerKey {
    match target.environment_id.as_deref() {
        Some(env) => McpServerKey::in_environment(env, &target.name),
        None => McpServerKey::unscoped(&target.name),
    }
}

fn project_path(config: &Config, target: &McpManageTarget) -> Option<Vec<String>> {
    Some(vec![
        preferences::PROJECTS.to_string(),
        preferences::root(config.cwd.as_path())?,
        preferences::source(target.plugin_id.as_deref()),
        target.name.clone(),
    ])
}

fn user_path(target: &McpManageTarget) -> Vec<String> {
    let mut path = preferences::path(&target.name, target.plugin_id.as_deref());
    path.push("enabled".into());
    path
}

fn describe(
    config: &Config,
    catalog: &codex_mcp::McpConfig,
    key: &McpServerKey,
) -> Option<McpManagedServer> {
    let server = catalog.mcp_server_catalog.server(key)?;
    let settings = server.config();
    let layers = &config.config_layer_stack;
    let user = layers.get_active_user_layer().map(|layer| &layer.config);
    let name = key.name();
    if key.scoped_environment_id().is_none()
        && matches!(name, "codex_tui" | crate::daemon_threads::NAMESPACE)
    {
        return None;
    }
    let (source, plugin_id) = match server.source() {
        McpServerSource::Config => ("User", None),
        McpServerSource::Plugin(plugin) | McpServerSource::SelectedPlugin(plugin) => {
            ("Plugin", Some(plugin.plugin_id().to_owned()))
        }
        _ => return None,
    };
    static REVISIONS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    let target = McpManageTarget {
        name: name.to_string(),
        environment_id: key.scoped_environment_id().map(str::to_owned),
        plugin_id,
        revision: format!(
            "{:x}",
            REVISIONS.hash_one(serde_json::to_vec(&settings.transport).ok()?)
        ),
    };
    let path = preferences::path(name, target.plugin_id.as_deref());
    let layer = layers
        .layers_low_to_high()
        .filter(|layer| preferences::value(&layer.config, &path).is_some())
        .last();
    let location = layer.and_then(|layer| match &layer.name {
        codex_config::ConfigLayerSource::User { file, .. } => Some(file.display().to_string()),
        _ => layer
            .config_folder()
            .map(|dir| dir.join("config.toml").display().to_string()),
    });
    let in_project =
        layer.is_some_and(|l| matches!(l.name, codex_config::ConfigLayerSource::Project { .. }));
    let enterprise = matches!(settings.auth, McpServerAuth::EmaAuth);
    let restriction = if let Some(reason) = &settings.disabled_reason
        && !matches!(reason, codex_config::McpServerDisabledReason::Unknown)
    {
        Some(format!("Blocked by {reason}"))
    } else if enterprise {
        Some("Enterprise policy manages this registration.".into())
    } else if preferences::locked(layers, &path) {
        Some("Session or administrator settings control this server.".into())
    } else {
        None
    };
    let user_enabled = user
        .and_then(|u| preferences::value(u, &path))
        .map(|entry| {
            entry
                .get("enabled")
                .and_then(toml::Value::as_bool)
                .unwrap_or(true)
        });
    let project_enabled =
        project_path(config, &target).and_then(|p| preferences::value(user?, &p)?.as_bool());
    Some(McpManagedServer {
        target,
        source: if in_project { "Project" } else { source }.into(),
        location,
        enabled: settings.enabled,
        user_enabled,
        project_enabled,
        restriction,
        enterprise,
        oauth: settings.enabled
            && (enterprise
                || matches!(
                    &settings.transport,
                    McpServerTransportConfig::StreamableHttp {
                        bearer_token_env_var: None,
                        ..
                    }
                ))
            && config.mcp_oauth_credentials_store_mode != OAuthCredentialsStoreMode::Disabled,
        status: None,
    })
}

fn edit(config: &Config, row: &McpManagedServer, action: Action) -> anyhow::Result<ConfigEdit> {
    if let Some(reason) = &row.restriction {
        anyhow::bail!("{reason}");
    }
    let segments = if matches!(action, Action::EnableUser | Action::DisableUser) {
        anyhow::ensure!(
            row.source != "Project"
                && (row.user_enabled.is_some() || row.target.plugin_id.is_some()),
            "This registration does not have a user setting"
        );
        user_path(&row.target)
    } else {
        project_path(config, &row.target)
            .ok_or_else(|| anyhow::anyhow!("The project path requires UTF-8"))?
    };
    if action == Action::Inherit {
        Ok(ConfigEdit::ClearPath { segments })
    } else {
        let enabled = matches!(action, Action::EnableUser | Action::EnableProject);
        Ok(ConfigEdit::SetPath {
            segments,
            value: toml_edit::value(enabled),
        })
    }
}

impl McpRequestProcessor {
    pub(crate) async fn manage_servers(
        &self,
        params: McpManageParams,
    ) -> Result<Option<ClientResponsePayload>, JSONRPCErrorError> {
        let (thread, _guard) = self.load_thread(&params.thread_id).await?;
        let current = thread.config().await;
        let config = self
            .config_manager
            .load_latest_config_with_session_layers(&current.config_layer_stack, &current.cwd)
            .await
            .map_err(|e| internal_error(e.to_string()))?;
        let (catalog, _) = thread.mcp_status_config_and_context(&config).await;
        let mut result = McpManageResponse {
            servers: vec![],
            messages: vec![],
            errors: vec![],
        };
        if params.action == Action::List {
            let statuses = thread.mcp_connection_statuses(&catalog).await;
            for (key, _) in catalog.mcp_server_catalog.servers() {
                if let Some(mut row) = describe(&config, &catalog, key) {
                    row.status = statuses.get(key).copied().map(Into::into);
                    result.servers.push(row);
                }
            }
            return Ok(Some(result.into()));
        }
        ensure_direct_input_allowed(&thread).await?;
        if params.targets.is_empty()
            || (params.action == Action::ClearAuthentication && params.targets.len() != 1)
        {
            return Err(invalid_request("Select a server".to_string()));
        }
        let mut edits = Vec::new();
        let mut reconnect = Vec::new();
        for target in &params.targets {
            let name = &target.name;
            let Some(row) =
                describe(&config, &catalog, &key(target)).filter(|r| r.target == *target)
            else {
                result.errors.push(format!("{name} changed. Reopen /mcp."));
                continue;
            };
            match params.action {
                Action::Reconnect | Action::ReconnectLoaded if row.enabled && !row.enterprise => {
                    reconnect.push(target)
                }
                Action::Reconnect | Action::ReconnectLoaded => result
                    .errors
                    .push(format!("{name} cannot reconnect in its current state.")),
                Action::ClearAuthentication => {
                    if !row.oauth {
                        return Err(invalid_request("This server does not use local OAuth."));
                    }
                    self.clear_login(&config, &catalog, target)
                        .await
                        .map_err(|e| internal_error(e.to_string()))?;
                    result
                        .messages
                        .push(format!("Cleared authentication for {name}."));
                    if !row.enterprise {
                        reconnect.push(target);
                    }
                }
                action => match edit(&config, &row, action) {
                    Ok(edit) => {
                        edits.push(edit);
                        let message = match action {
                            Action::EnableProject => format!("Enabled {name} in this project."),
                            Action::DisableProject => format!("Disabled {name} in this project."),
                            Action::Inherit => {
                                format!("{name} now inherits its settings in this project.")
                            }
                            Action::EnableUser => {
                                format!("Enabled {name} for projects without an override.")
                            }
                            Action::DisableUser => {
                                format!("Disabled {name} for projects without an override.")
                            }
                            _ => unreachable!("only settings edits create messages here"),
                        };
                        result.messages.push(message);
                    }
                    Err(error) => result.errors.push(format!("{name}: {error}")),
                },
            }
        }
        if !edits.is_empty() {
            ConfigEditsBuilder::for_config(&config)
                .with_edits(edits)
                .apply()
                .await
                .map_err(|e| internal_error(format!("Could not save MCP settings: {e}")))?;
            if let Err(e) =
                crate::mcp_refresh::reload_mcp_config(&self.thread_manager, &self.config_manager)
                    .await
            {
                result
                    .errors
                    .push(format!("Saved settings but could not reload MCP: {e}"));
            }
        }
        if !reconnect.is_empty() {
            let loaded = matches!(
                params.action,
                Action::ReconnectLoaded | Action::ClearAuthentication
            );
            let mut threads = vec![Arc::clone(&thread)];
            if loaded {
                for id in self.thread_manager.list_thread_ids().await {
                    if let Ok(other) = self.thread_manager.get_thread(id).await
                        && !Arc::ptr_eq(&thread, &other)
                    {
                        threads.push(other);
                    }
                }
            }
            let mut counts = vec![0usize; reconnect.len()];
            for chat in threads {
                let (live, _) = chat.current_mcp_config_and_runtime_context().await;
                let cfg = chat.config().await;
                let mut keys = vec![];
                for target in &reconnect {
                    let k = key(target);
                    if describe(&cfg, &live, &k).is_some_and(|r| r.enabled && &r.target == *target)
                    {
                        keys.push(k);
                    }
                }
                if keys.is_empty() {
                    continue;
                }
                match chat.reconnect_mcp(&keys).await {
                    Ok(()) => {
                        for (index, target) in reconnect.iter().enumerate() {
                            if keys.contains(&key(target)) {
                                counts[index] += 1;
                            }
                        }
                    }
                    Err(err) => result.errors.push(format!("Could not reconnect: {err}")),
                }
            }
            for (target, count) in reconnect.iter().zip(counts) {
                if count == 0 {
                    result
                        .errors
                        .push(format!("{} is not active. Run /reload mcp.", target.name));
                } else {
                    result.messages.push(format!(
                        "Reconnecting {} in {count} {}.",
                        target.name,
                        if count == 1 { "chat" } else { "chats" }
                    ));
                }
            }
        }
        Ok(Some(result.into()))
    }

    async fn clear_login(
        &self,
        config: &Config,
        catalog: &codex_mcp::McpConfig,
        target: &McpManageTarget,
    ) -> anyhow::Result<()> {
        let registration = catalog
            .mcp_server_catalog
            .server(&key(target))
            .ok_or_else(|| anyhow::anyhow!("Server changed"))?;
        let server = registration.config();
        let mode = config.mcp_oauth_credentials_store_mode;
        let backend = config.auth_keyring_backend_kind();
        if matches!(server.auth, McpServerAuth::EmaAuth) {
            #[cfg(target_os = "macos")]
            anyhow::ensure!(
                mode != OAuthCredentialsStoreMode::File,
                "Enterprise MCP logout requires Keychain"
            );
            let auth = self.auth_manager.auth().await;
            let scope = ema_auth_scope(auth.as_ref()).ok_or_else(|| {
                anyhow::anyhow!("Sign in to Codex before clearing enterprise authorization")
            })?;
            let profile = config
                .mcp_enterprise_managed_auth
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Missing trusted enterprise profile"))?;
            codex_rmcp_client::delete_enterprise_oauth_tokens(
                &profile.idp.credential_name(&scope),
                &profile.idp.issuer,
                mode,
                backend,
            )
            .await
            .map_err(|_| anyhow::anyhow!("Could not remove enterprise authorization"))?;
            crate::mcp_refresh::reload_mcp_config(&self.thread_manager, &self.config_manager)
                .await?;
        } else if let McpServerTransportConfig::StreamableHttp { url, .. } = &server.transport {
            codex_rmcp_client::delete_oauth_tokens(
                server.oauth_credential_name(&target.name).as_ref(),
                url,
                mode,
                backend,
            )
            .await
            .map_err(|_| anyhow::anyhow!("Could not remove MCP credentials"))?;
        } else {
            anyhow::bail!("This server does not support OAuth");
        }
        Ok(())
    }
}
