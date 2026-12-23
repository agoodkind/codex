//! [ag] Fork additions to `runtime`.

use super::*;

impl McpRuntime {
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
                if !settings.enabled
                    || !settings.is_local_environment()
                    || server.credential_policy()
                        != crate::server::McpCredentialPolicy::HostFallbackAllowed
                {
                    return false;
                }
                // [ag] The original Apps registration omits the token variable when it is absent.
                if server.is_host_owned_apps() {
                    let name = crate::mcp::CODEX_CONNECTORS_TOKEN_ENV_VAR;
                    if previous.vars().get(name) != snapshot.vars().get(name) {
                        return true;
                    }
                }
                crate::server::launch_inputs(settings, &previous)
                    != crate::server::launch_inputs(settings, snapshot)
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
