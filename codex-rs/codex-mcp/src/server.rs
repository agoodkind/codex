use std::collections::HashMap;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

// [ag] In-process MCP transport support.
use crate::McpInProcessTransportProvider;
use crate::McpRequestAuthProvider;
use crate::McpServerKey;
use crate::auth::McpAuthProvider;
use crate::auth::McpRequestAuthSession;
use crate::mcp::CODEX_APPS_MCP_SERVER_NAME;
use crate::runtime::McpRuntimeContext;
use codex_config::AppToolApproval;
use codex_config::McpServerAuth;
use codex_config::McpServerConfig;
use codex_config::McpServerOAuthConfig;
use codex_config::McpServerTransportConfig;
use codex_config::types::AuthKeyringBackendKind;
use codex_config::types::OAuthCredentialsStoreMode;
use codex_connectors::ConnectorRuntimeContextKey;
use codex_exec_server::Environment;
use codex_login::CodexAuth;
use codex_protocol::mcp::ClientMcpExtensions;
use codex_rmcp_client::McpOAuthRefreshMode;
use codex_rmcp_client::McpProtocolMode;
use codex_rmcp_client::StoredOAuthCredentialSnapshot;
use codex_rmcp_client::StoredOAuthTokens;
use codex_utils_path_uri::PathUri;
use codex_utils_redacted_string::RedactedString;
use rmcp::model::ElicitationCapability;
use tracing::warn;

// [ag] See fork.rs.
mod fork;
pub(crate) use fork::launch_inputs;

/// Authority to resolve environment-variable credentials, retained independently of
/// executor capabilities so a reconnect cannot promote guest configuration to host access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum McpCredentialPolicy {
    /// Host-configured servers retain local and legacy remote credential resolution.
    HostFallbackAllowed,
    /// Executor-discovered names must never be looked up in the host environment.
    ExecutorOnly,
}

/// MCP server after runtime additions have been applied.
#[derive(Debug, Clone)]
pub struct EffectiveMcpServer {
    pub(crate) parent_socket: Option<codex_rmcp_client::ParentSocket>,
    config: McpServerConfig,
    request_auth_provider: Option<McpRequestAuthSession>,
    request_hook: Option<crate::McpRequestHookProvider>,
    // [ag] Optional in-process transport for daemon-owned servers.
    in_process_transport: Option<McpInProcessTransportProvider>,
    credential_policy: McpCredentialPolicy,
    agent_plugin: bool,
    requires_read_only_mcp_tools: bool,
}

impl EffectiveMcpServer {
    /// Constructs an effective server from host-owned configuration.
    pub fn from_host_config(config: McpServerConfig) -> Self {
        Self::from_config_with_policy(config, McpCredentialPolicy::HostFallbackAllowed)
    }

    pub(crate) fn from_config_with_policy(
        config: McpServerConfig,
        credential_policy: McpCredentialPolicy,
    ) -> Self {
        Self {
            config,
            request_auth_provider: None,
            request_hook: None,
            in_process_transport: None,
            credential_policy,
            parent_socket: None,
            agent_plugin: false,
            requires_read_only_mcp_tools: false,
        }
    }

    pub(crate) fn credential_policy(&self) -> McpCredentialPolicy {
        self.credential_policy
    }

    pub(crate) fn with_request_hook(mut self, hook: Option<crate::McpRequestHookProvider>) -> Self {
        self.request_hook = hook;
        self
    }
    pub(crate) fn with_request_auth_provider(
        mut self,
        request_auth_provider: Option<McpRequestAuthProvider>,
    ) -> Self {
        self.request_auth_provider = request_auth_provider.map(McpRequestAuthProvider::bind);
        self
    }
    // [ag] Attach an in-process transport provider.
    pub(crate) fn with_in_process_transport(
        mut self,
        in_process_transport: Option<McpInProcessTransportProvider>,
    ) -> Self {
        self.in_process_transport = in_process_transport;
        self
    }

    pub(crate) fn request_hook(&self) -> Option<&crate::McpRequestHookProvider> {
        self.request_hook.as_ref()
    }
    pub(crate) fn request_auth_provider(&self) -> Option<&McpRequestAuthSession> {
        self.request_auth_provider.as_ref()
    }
    // [ag] Return the in-process transport provider if configured.
    pub(crate) fn in_process_transport(&self) -> Option<&McpInProcessTransportProvider> {
        self.in_process_transport.as_ref()
    }

    pub fn with_agent_plugin(mut self, agent_plugin: bool) -> Self {
        self.agent_plugin = agent_plugin;
        self
    }

    pub(crate) fn with_read_only_mcp_tools(mut self, requires_read_only_mcp_tools: bool) -> Self {
        self.requires_read_only_mcp_tools = requires_read_only_mcp_tools;
        self
    }

    pub(crate) fn requires_read_only_mcp_tools(&self) -> bool {
        self.requires_read_only_mcp_tools
    }

    pub fn config(&self) -> &McpServerConfig {
        &self.config
    }

    /// Checks whether Core can discover the protocol of a local stdio server.
    ///
    /// The reserved `codex_apps` server has a per-chat catalog. Servers with runtime or
    /// enterprise-managed credentials need that chat's authentication state.
    pub(crate) fn can_discover_local_stdio(
        &self,
        server_name: &str,
        runtime_auth_provider: Option<&McpAuthProvider>,
    ) -> bool {
        server_name != CODEX_APPS_MCP_SERVER_NAME
            && self.in_process_transport.is_none()
            && self.config.is_local_environment()
            && runtime_auth_provider.is_none()
            && !matches!(self.config.auth, McpServerAuth::EmaAuth)
            && self
                .stdio_protocol_mode(McpProtocolMode::DiscoverLocalStdio)
                .is_some()
    }

    /// Returns the handshake a stdio launch would use, or `None` for HTTP or an invalid version.
    pub(crate) fn stdio_protocol_mode(&self, mode: McpProtocolMode) -> Option<McpProtocolMode> {
        let McpServerTransportConfig::Stdio { env, .. } = &self.config.transport else {
            return None;
        };
        let version = env
            .as_ref()
            .and_then(|env| env.get("CODEX_MCP_PROTOCOL_VERSION"));
        mode.stdio_mode(version.map(OsStr::new)).ok()
    }

    pub(crate) fn with_parent_socket(
        mut self,
        socket: Option<codex_rmcp_client::ParentSocket>,
    ) -> Self {
        self.parent_socket = socket;
        self
    }

    pub fn enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn required(&self) -> bool {
        self.config.required
    }

    pub fn is_agent_plugin(&self) -> bool {
        self.agent_plugin
    }
}

pub(crate) fn has_explicit_http_authorization(config: &McpServerConfig) -> bool {
    let McpServerTransportConfig::StreamableHttp {
        bearer_token_env_var,
        http_headers,
        env_http_headers,
        ..
    } = &config.transport
    else {
        return false;
    };

    if bearer_token_env_var.is_some()
        || env_http_headers
            .as_ref()
            .is_some_and(|headers| !headers.is_empty())
    {
        return false;
    }

    http_headers.as_ref().is_some_and(|headers| {
        headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("authorization")
                && !value.trim().is_empty()
                && value
                    .bytes()
                    .all(|byte| byte == b'\t' || (byte >= b' ' && byte != 0x7f))
        })
    })
}

mod identity; // [ag]
pub(crate) use identity::McpServerConnectionIdentity;
use identity::referenced_environment_variables;

/// Transport origin retained for metrics and diagnostics after server launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum McpServerOrigin {
    Stdio,
    StreamableHttp(String),
}

impl McpServerOrigin {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Stdio => "stdio",
            Self::StreamableHttp(origin) => origin,
        }
    }

    fn from_transport(transport: &McpServerTransportConfig) -> Option<Self> {
        match transport {
            McpServerTransportConfig::StreamableHttp { url, .. } => {
                let parsed = url::Url::parse(url).ok()?;
                Some(Self::StreamableHttp(parsed.origin().ascii_serialization()))
            }
            McpServerTransportConfig::Stdio { .. } => Some(Self::Stdio),
        }
    }
}

/// Semantic metadata that must survive after the server is launched.
#[derive(Debug, Clone)]
pub(crate) struct McpServerMetadata {
    pub(crate) server_key: McpServerKey,
    pub environment_id: String,
    pub pollutes_memory: bool,
    pub origin: Option<McpServerOrigin>,
    pub supports_parallel_tool_calls: bool,
    pub default_tools_approval_mode: Option<AppToolApproval>,
    pub tool_approval_modes: HashMap<String, AppToolApproval>,
}

impl McpServerMetadata {
    pub fn tool_approval_mode(&self, tool_name: &str) -> AppToolApproval {
        self.tool_approval_modes
            .get(tool_name)
            .copied()
            .or(self.default_tools_approval_mode)
            .unwrap_or_default()
    }

    pub(crate) fn new(server_key: McpServerKey, server: &EffectiveMcpServer) -> Self {
        let config = server.config();
        Self {
            server_key,
            environment_id: config.environment_id.clone(),
            pollutes_memory: true,
            origin: McpServerOrigin::from_transport(&config.transport),
            supports_parallel_tool_calls: config.supports_parallel_tool_calls,
            default_tools_approval_mode: config.default_tools_approval_mode,
            tool_approval_modes: config
                .tools
                .iter()
                .filter_map(|(name, config)| {
                    config
                        .approval_mode
                        .map(|approval_mode| (name.clone(), approval_mode))
                })
                .collect(),
        }
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
