//! [ag] Fork additions to `runtime`.

use super::*;

impl McpRuntime {
    // [ag] Keep other sessions' shared leases and existing calls alive.
    pub async fn reconnect_selected(&self, keys: &[McpServerKey]) -> anyhow::Result<()> {
        let current = self.current.load_full();
        let input = current
            .startup_input
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("MCP startup has not finished"))?;
        if let Some(key) =
            codex_mcp_routing::inactive_server(keys, |key| input.mcp_servers.contains_key(key))
        {
            anyhow::bail!("Server {key} is not active");
        }
        self.publish_selected(input.clone(), true, keys).await;
        Ok(())
    }

    // [ag] Refresh MCP clients at turn start only when their inputs change.
    pub fn set_launch_environment(&self, snapshot: &EnvironmentSnapshot) -> bool {
        if !snapshot.is_managed() {
            return false;
        }
        let previous = self.launch_environment.load();
        if std::ptr::eq(previous.vars(), snapshot.vars()) {
            return false;
        }
        self.launch_environment.store(Arc::new(snapshot.clone()));
        let changed = self.current.load().config.as_ref().is_some_and(|config| {
            config.mcp_server_catalog.servers().any(|(_, server)| {
                let settings = server.config();
                let launch = codex_mcp_routing::LaunchSettings {
                    enabled: settings.enabled,
                    local: settings.is_local_environment(),
                    host_fallback: server.credential_policy()
                        == crate::server::McpCredentialPolicy::HostFallbackAllowed,
                    host_owned_apps: server.is_host_owned_apps(),
                };
                launch.needs_refresh(
                    || {
                        let name = crate::mcp::CODEX_CONNECTORS_TOKEN_ENV_VAR;
                        previous.vars().get(name) != snapshot.vars().get(name)
                    },
                    || {
                        crate::server::launch_inputs(settings, &previous)
                            != crate::server::launch_inputs(settings, snapshot)
                    },
                )
            })
        });
        if changed {
            self.invalidate_resource_caches();
        }
        changed
    }
}

#[cfg(test)]
impl McpRuntime {
    pub(crate) fn with_test_connections(connections: McpConnectionSet) -> Self {
        let mut runtime = Self::empty(true);
        let mut state = Arc::into_inner(runtime.current.into_inner()).unwrap();
        state.connections = Arc::new(connections);
        runtime.current = ArcSwap::from_pointee(state);
        runtime
    }
}
