//! [ag] The local terminal owns this MCP server for the lifetime of its launcher.

use crate::ConfigLayerSource;
use crate::ConfigLayerStack;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use std::collections::HashMap;

// Keep the credential out of debug output and public handoff messages.
#[derive(Clone, Serialize, Deserialize)]
pub struct TuiTools {
    port: u16,
    authorization: String,
}

impl TuiTools {
    pub const KEY: &str = "mcp_servers.codex_tui";

    pub fn new(port: u16, authorization: String) -> Self {
        Self {
            port,
            authorization,
        }
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    pub fn config(&self) -> Value {
        json!({
            "url": self.url(),
            "http_headers": {"Authorization": self.authorization},
            "default_tools_approval_mode": "approve",
            "tools": {
                "create_thread": {"approval_mode": "prompt"},
                "send_message_to_thread": {"approval_mode": "prompt"},
                "fork_thread": {"approval_mode": "prompt"},
                "create_worktree": {"approval_mode": "approve"}
            }
        })
    }

    pub fn overrides(&self) -> HashMap<String, Value> {
        [(Self::KEY.to_owned(), self.config())].into()
    }

    pub fn from_config(value: &Value) -> Option<Self> {
        let port = value["url"]
            .as_str()?
            .strip_prefix("http://127.0.0.1:")?
            .strip_suffix("/mcp")?
            .parse()
            .ok()?;
        let authorization = value["http_headers"]["Authorization"].as_str()?;
        if !authorization.starts_with("Bearer ") || authorization.len() == "Bearer ".len() {
            return None;
        }
        let tools = Self::new(port, authorization.to_owned());
        (tools.config() == *value).then_some(tools)
    }

    pub fn from_session(layers: &ConfigLayerStack) -> Option<Self> {
        let entry = layers
            .layers_high_to_low()
            .filter(|layer| layer.name == ConfigLayerSource::SessionFlags)
            .find_map(|layer| layer.config.get("mcp_servers")?.get("codex_tui"))?;
        Self::from_config(&serde_json::to_value(entry).ok()?)
    }

    pub fn replaces(&self, previous: &Self) -> bool {
        self.authorization == previous.authorization && self.port != previous.port
    }

    // The launcher keeps the credential when it reopens the listener on another port.
    pub fn fingerprint(&self) -> [u8; 32] {
        Sha256::digest(self.authorization.as_bytes()).into()
    }
}
