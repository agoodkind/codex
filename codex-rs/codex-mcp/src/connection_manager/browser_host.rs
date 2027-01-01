//! [ag] OpenAI's app server launches OpenAI's desktop tools. The fork owns
//! the MCP session, including tool admission, approvals, and turn cleanup.

use super::ManagedClient;
use super::McpConnectionSet;
use crate::McpConfig;
use crate::McpServerKey;
use crate::McpServerSource;
use crate::rmcp_client::mcp_initialize_request_params;
use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use codex_config::McpServerConfig;
use codex_config::McpServerEnvVar;
use codex_config::McpServerTransportConfig;
use codex_mcp_routing::desktop;
use codex_mcp_routing::desktop::DesktopTool;
use codex_mcp_routing::desktop::Registration;
use codex_mcp_routing::desktop::Reuse;
use codex_mcp_routing::desktop::Source;
use codex_protocol::launch_environment::EnvironmentSnapshot;
use codex_protocol::mcp::ClientMcpExtensions;
use codex_rmcp_client::InProcessTransportFactory;
use codex_rmcp_client::RmcpClient;
use codex_rmcp_client::SendElicitation;
use codex_rmcp_client::ToolCallOptions;
use codex_rmcp_client::ToolCallTimeout;
use futures::future::BoxFuture;
use rmcp::model::CallToolResult;
use rmcp::model::ServerCapabilities;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;
use tokio::io::DuplexStream;
use tokio::process::Command;
use tokio::sync::OnceCell;

const PROCESS_HANDLE: &str = "desktop-tool";

#[path = "browser_host/registration.rs"]
mod registration; // [ag]
pub(super) use registration::identify;
pub(super) use registration::reuse;

#[derive(Clone)]
pub(super) struct ToolHost {
    tool: DesktopTool,
    environment: EnvironmentSnapshot,
    extensions: ClientMcpExtensions,
    ask: Arc<SendElicitation>,
    session: Arc<OnceCell<RmcpClient>>,
}

impl ToolHost {
    pub(super) fn new(
        tool: DesktopTool,
        environment: EnvironmentSnapshot,
        extensions: ClientMcpExtensions,
        ask: SendElicitation,
    ) -> Self {
        Self {
            tool,
            environment,
            extensions,
            ask: Arc::new(ask),
            session: Arc::default(),
        }
    }

    async fn connect(&self, key: &McpServerKey, config: &McpConfig) -> Result<RmcpClient> {
        let registration = config
            .mcp_server_catalog
            .server(key)
            .context("Missing desktop MCP registration")?;
        let McpServerTransportConfig::Stdio { env, env_vars, .. } =
            &registration.config().transport
        else {
            bail!("ChatGPT requires a local desktop tool process")
        };
        let overrides = env.as_ref().map(|vars| {
            vars.iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect()
        });
        let environment =
            codex_rmcp_client::local_mcp_environment(&self.environment, overrides, env_vars)?;
        let transport = ToolTransport {
            tool: self.tool,
            home: config.codex_home.clone(),
            cwd: config.host_cwd.to_path_buf(),
            environment: environment
                .into_iter()
                .map(|(name, value)| {
                    Ok((
                        name.into_string()
                            .map_err(|_| anyhow::anyhow!("Invalid desktop tool variable name"))?,
                        value
                            .into_string()
                            .map_err(|_| anyhow::anyhow!("Invalid desktop tool variable value"))?,
                    ))
                })
                .collect::<Result<_>>()?,
        };
        let client = RmcpClient::new_in_process_client(Arc::new(transport))
            .await?
            .with_read_only_tools(config.client.requires_read_only_mcp_tools);
        let ask = Arc::clone(&self.ask);
        client
            .initialize(
                mcp_initialize_request_params(
                    config.client.client_elicitation_capability.clone(),
                    self.extensions.clone(),
                ),
                registration.config().startup_timeout_sec,
                Box::new(move |id, request| ask(id, request)),
            )
            .await?;
        Ok(client)
    }
}

/// The client for one server. Each chat starts its own desktop tools.
pub(crate) struct RoutedClient<'a> {
    connections: &'a McpConnectionSet,
    key: &'a McpServerKey,
    client: &'a ManagedClient,
}

impl std::ops::Deref for RoutedClient<'_> {
    type Target = ManagedClient;

    fn deref(&self) -> &ManagedClient {
        self.client
    }
}

impl McpConnectionSet {
    pub(crate) fn route<'a>(
        &'a self,
        key: &'a McpServerKey,
        client: &'a ManagedClient,
    ) -> RoutedClient<'a> {
        RoutedClient {
            connections: self,
            key,
            client,
        }
    }
}

impl RoutedClient<'_> {
    pub(crate) async fn call_tool<'a>(
        &self,
        name: String,
        arguments: Option<Value>,
        metadata: impl Fn(&ServerCapabilities) -> Result<Option<Value>> + Send + Sync,
        options: impl Into<ToolCallOptions<'a>>,
        admit: impl Fn() -> Result<()> + Send + Sync,
    ) -> Result<CallToolResult> {
        let options = options.into();
        let Some(host) = self.connections.tool_hosts.get(self.key) else {
            return self
                .client
                .call_tool(name, arguments, metadata, options, admit)
                .await;
        };
        let config = self
            .connections
            .config
            .as_ref()
            .context("Missing desktop MCP configuration")?;
        if name == "turn_ended" && host.session.get().is_none() {
            admit()?;
            return Ok(CallToolResult::success(Vec::new()));
        }
        let start = tokio::time::Instant::now();
        let connect = host
            .session
            .get_or_try_init(|| host.connect(self.key, config));
        let limit = match options.timeout {
            ToolCallTimeout::Overall(limit) => limit,
            ToolCallTimeout::PerRequest { initial, .. } => Some(initial),
        };
        let session = match limit {
            Some(limit) => tokio::time::timeout(limit, connect)
                .await
                .context("Desktop tool host startup timed out")??,
            None => connect.await?,
        };
        session
            .call_tool_with_admission(
                name,
                arguments,
                metadata,
                ToolCallOptions {
                    timeout: match options.timeout {
                        ToolCallTimeout::Overall(limit) => ToolCallTimeout::Overall(
                            limit.map(|duration| duration.saturating_sub(start.elapsed())),
                        ),
                        ToolCallTimeout::PerRequest { initial, follow_up } => {
                            ToolCallTimeout::PerRequest {
                                initial: initial.saturating_sub(start.elapsed()),
                                follow_up,
                            }
                        }
                    },
                    on_progress: options.on_progress,
                },
                None,
                admit,
            )
            .await
    }
}

#[derive(Clone)]
struct ToolTransport {
    tool: DesktopTool,
    home: PathBuf,
    cwd: PathBuf,
    environment: HashMap<String, String>,
}

impl InProcessTransportFactory for ToolTransport {
    fn open(&self) -> BoxFuture<'static, io::Result<DuplexStream>> {
        let transport = self.clone();
        Box::pin(async move { transport.start().await.map_err(io::Error::other) })
    }
}

#[path = "browser_host/executable.rs"]
mod executable; // [ag]
use executable::verified_executable;

impl ToolTransport {
    async fn start(self) -> Result<DuplexStream> {
        let executable = self.home.join("packages/standalone/current/bin/codex");
        let path = verified_executable(&executable, "codex").await?;
        let (program, identifier, args) = self.tool.executable(&self.home);
        let program = verified_executable(&program, identifier).await?;
        let mut command = vec![program.to_str().context("Invalid desktop tool path")?];
        command.extend_from_slice(args);
        let mut child = Command::new(path)
            .args(["--no-daemon", "app-server", "--stdio"])
            .env_clear()
            .envs(
                codex_rmcp_client::local_mcp_env_names()
                    .filter_map(|name| self.environment.get(name).map(|value| (name, value))),
            )
            .env("CODEX_HOME", &self.home)
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context("Cannot start the Desktop tool host")?;
        let mut input = child.stdin.take().context("Missing app server input")?;
        let mut output =
            BufReader::new(child.stdout.take().context("Missing app server output")?).lines();
        send(
            &mut input,
            json!({"id":1, "method":"initialize","params":{
                "clientInfo":{"name":"codex_fork_desktop","version":codex_build_info::runtime_version()},
                "capabilities":{"experimentalApi":true}
            }}),
        )
        .await?;
        response(&mut output, 1).await?;
        send(&mut input, json!({"method":"initialized","params":{}})).await?;
        send(&mut input,json!({"id":2, "method":"process/spawn","params":{
            "processHandle":PROCESS_HANDLE,"command":command,"cwd":self.cwd,"env":self.environment,
            "streamStdin":true,"streamStdoutStderr":true,"outputBytesCap":null,"timeoutMs":null
        }})).await?;
        response(&mut output, 2).await?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            if let Err(error) = relay(server, input, output).await {
                tracing::warn!("Desktop tool host stopped: {error:#}");
            }
            // Closing stdin lets the app server terminate its connection-owned tool.
            if tokio::time::timeout(Duration::from_secs(5), child.wait())
                .await
                .is_err()
            {
                tracing::warn!("Desktop tool host did not exit after EOF");
            }
        });
        Ok(client)
    }
}

#[path = "browser_host/relay.rs"]
mod relay; // [ag]
use relay::relay;
use relay::response;
use relay::send;

// Keep both directions independent. A browser screenshot can exceed the buffer
// while the client is still sending the next request or an approval response.
#[cfg(test)]
#[path = "browser_host_tests.rs"]
mod tests;
