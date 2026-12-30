//! [ag] The server resolves configuration paths and credentials from the active thread.
use super::*;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct McpManageParams {
    pub thread_id: String,
    pub action: McpManageAction,
    pub targets: Vec<McpManageTarget>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub enum McpManageAction {
    List,
    EnableProject,
    DisableProject,
    Inherit,
    EnableUser,
    DisableUser,
    Reconnect,
    ReconnectLoaded,
    ClearAuthentication,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct McpManageTarget {
    pub name: String,
    pub environment_id: Option<String>,
    pub plugin_id: Option<String>,
    /// Identifies the registration displayed when the menu opened.
    pub revision: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct McpManagedServer {
    pub target: McpManageTarget,
    pub source: String,
    pub location: Option<String>,
    pub enabled: bool,
    pub user_enabled: Option<bool>,
    pub project_enabled: Option<bool>,
    pub restriction: Option<String>,
    pub oauth: bool,
    pub enterprise: bool,
    pub status: Option<McpServerConnectionStatus>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export_to = "v2/")]
pub struct McpManageResponse {
    pub servers: Vec<McpManagedServer>,
    pub messages: Vec<String>,
    pub errors: Vec<String>,
}
