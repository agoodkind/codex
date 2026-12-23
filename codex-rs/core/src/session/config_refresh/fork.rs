//! [ag] Fork additions to `config_refresh`.

use super::*;

impl crate::CodexThread {
    pub async fn reconnect_tui_tools(&self, tools: &codex_config::TuiTools) -> std::io::Result<()> {
        use codex_config::types::McpServerTransportConfig;

        {
            let mut state = self.session.state.lock().await;
            let current = &mut state.session_configuration.original_config_do_not_use;
            let Some(previous) = codex_config::TuiTools::from_session(&current.config_layer_stack)
            else {
                return Ok(());
            };
            if !tools.replaces(&previous) {
                return Ok(());
            }
            let mut config = current.as_ref().clone();
            let mut servers = config.mcp_servers.get().clone();
            let Some(server) = servers.get_mut("codex_tui") else {
                return Ok(());
            };
            let McpServerTransportConfig::StreamableHttp { url, .. } = &mut server.transport else {
                return Ok(());
            };
            if *url != previous.url() {
                return Ok(());
            }
            *url = tools.url();
            config
                .mcp_servers
                .set(servers)
                .map_err(std::io::Error::other)?;
            let layer = toml::Value::try_from(
                serde_json::json!({"mcp_servers": {"codex_tui": tools.config()}}),
            )
            .map_err(std::io::Error::other)?;
            config.config_layer_stack = config.config_layer_stack.with_session_config(layer)?;
            *current = Arc::new(config);
            state.guardian_config_snapshots.clear();
            self.session
                .mark_mcp_runtime_dirty(McpRefreshReason::McpConfigReloaded);
        }
        self.session.schedule_mcp_prewarm();
        Ok(())
    }
}
