//! [ag] Fork additions to `config_refresh`.

use super::*;
use crate::active_turn_record::TerminalOwner;
use codex_config::TuiTools;
use codex_config::types::McpServerTransportConfig;

// The daemon starts a continuation before the terminal can finish resuming the chat.
// Notify keeps a permit if the terminal reconnects before the first model request.
#[derive(Default)]
struct TerminalReady(tokio::sync::Notify);

#[cfg(test)]
mod tests;

impl Session {
    pub(in crate::session) async fn wait_for_recovered_terminal(
        &self,
        turn: &crate::TurnContext,
        cancellation: &tokio_util::sync::CancellationToken,
    ) {
        let store = &self.services.thread_extension_data;
        if store.get::<TerminalOwner>().is_none()
            || turn.turn_metadata_state.current_turn_trigger().as_deref() != Some("daemon_recovery")
        {
            return;
        }
        let ready = store.get_or_init(TerminalReady::default);
        // Unattended chats must continue even when the original terminal has closed.
        tokio::select! {
            _ = ready.0.notified() => {}
            _ = cancellation.cancelled() => {}
            _ = tokio::time::sleep(std::time::Duration::from_secs(5)) => {
                tracing::warn!("The original terminal did not reconnect before the first model request");
            }
        }
    }
}

impl crate::CodexThread {
    pub async fn reconnect_tui_tools(&self, tools: &TuiTools) -> std::io::Result<()> {
        {
            let mut state = self.session.state.lock().await;
            let current = &mut state.session_configuration.original_config_do_not_use;
            let existing = current.mcp_servers.get().get("codex_tui");
            let server = if let Some(previous) = TuiTools::from_session(&current.config_layer_stack)
            {
                if !tools.replaces(&previous) {
                    return Ok(());
                }
                let Some(mut server) = existing.cloned() else {
                    return Ok(());
                };
                let McpServerTransportConfig::StreamableHttp { url, .. } = &mut server.transport
                else {
                    return Ok(());
                };
                if *url != previous.url() {
                    return Ok(());
                }
                *url = tools.url();
                server
            } else {
                // Only the launcher that owned the interrupted turn can restore a missing server.
                let owner = self.thread_extension_data().get::<TerminalOwner>();
                if existing.is_some()
                    || owner.as_deref() != Some(&TerminalOwner(tools.fingerprint()))
                {
                    return Ok(());
                }
                serde_json::from_value(tools.config()).map_err(std::io::Error::other)?
            };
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
        let store = self.thread_extension_data();
        if store.get::<TerminalOwner>().is_some() {
            store.get_or_init(TerminalReady::default).0.notify_one();
        }
        Ok(())
    }
}
