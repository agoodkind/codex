//! [ag] In-process MCP transport provider for daemon-owned servers.

use std::fmt;
use std::sync::Arc;

use codex_rmcp_client::InProcessTransportFactory;

/// Identifies an in-process MCP server transport without exposing transport internals.
#[derive(Clone)]
pub struct McpInProcessTransportProvider(Arc<dyn InProcessTransportFactory>);

impl McpInProcessTransportProvider {
    pub fn new(factory: Arc<dyn InProcessTransportFactory>) -> Self {
        Self(factory)
    }

    pub(crate) fn factory(&self) -> Arc<dyn InProcessTransportFactory> {
        Arc::clone(&self.0)
    }
}

impl fmt::Debug for McpInProcessTransportProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("McpInProcessTransportProvider")
    }
}

impl PartialEq for McpInProcessTransportProvider {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
#[path = "in_process_tests.rs"]
mod tests;
