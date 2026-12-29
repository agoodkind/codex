//! [ag] Fork state in a chat widget: provider details, MCP commands, usage, and side chat storage.

use super::*;

/// Fork state in a chat widget: provider details, MCP commands, usage, and side chat storage.
#[derive(Default)]
pub(crate) struct WidgetForkState {
    pub(crate) previews: crate::app::image_previews::Viewer,
    pub(super) offline: offline::Offline,
    pub(in crate::chatwidget) provider_picker: provider_models::ProviderPicker,
    // Keep discovery and invocation scoped to this editor.
    pub(in crate::chatwidget) mcp_commands: mcp_commands::CommandCatalog,
    pub(crate) provider_usage: Vec<codex_protocol::protocol::ModelTokenUsage>,
    pub(in crate::chatwidget) provider_limits: provider_limits::ProviderLimits,
    pub(crate) background_usage: crate::token_usage::BackgroundUsage,
    pub(crate) side_storage: Option<crate::app_server_session::SideChatStorage>,
}
