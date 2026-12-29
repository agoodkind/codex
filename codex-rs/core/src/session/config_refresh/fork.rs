//! [ag] Fork additions to `config_refresh`.

use super::*;
use codex_config::TuiTools;
use codex_config::types::McpServerTransportConfig;

impl crate::CodexThread {
    // [ag] Re-evaluate extension MCP contributions after a local client promotes a remote-only chat.
    pub fn refresh_mcp_for_extension_change(&self) {
        self.session
            .mark_mcp_runtime_dirty(McpRefreshReason::McpConfigReloaded);
        self.session.schedule_mcp_prewarm();
    }

    pub async fn reconnect_tui_tools(&self, tools: &TuiTools) -> std::io::Result<()> {
        {
            let mut state = self.session.state.lock().await;
            let current = &mut state.session_configuration.original_config_do_not_use;
            let existing = current.mcp_servers.get().get("codex_tui");
            let Some(previous) = TuiTools::from_session(&current.config_layer_stack) else {
                return Ok(());
            };
            if !tools.replaces(&previous) {
                return Ok(());
            }
            let Some(mut server) = existing.cloned() else {
                return Ok(());
            };
            let McpServerTransportConfig::StreamableHttp { url, .. } = &mut server.transport else {
                return Ok(());
            };
            if *url != previous.url() {
                return Ok(());
            }
            *url = tools.url();
            let mut config = current.as_ref().clone();
            let mut servers = config.mcp_servers.get().clone();
            servers.insert("codex_tui".to_string(), server);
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
