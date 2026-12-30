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
use codex_config::McpServerTransportConfig;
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

const NODE_SERVER: &str = "node_repl";
const BUNDLED_COMMAND: &str = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl";
const SKY_CLIENT: &str = "computer-use/Codex Computer Use.app/Contents/SharedSupport/SkyComputerUseClient.app/Contents/MacOS/SkyComputerUseClient";
const HISTORY_LAUNCHER: &str = "./bin/computer-use-client-launcher";
const PROCESS_HANDLE: &str = "desktop-tool";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DesktopTool {
    Node,
    ComputerUse,
    ComputerHistory,
}

impl DesktopTool {
    pub(super) fn identify(
        key: &McpServerKey,
        source: &McpServerSource,
        config: &McpServerConfig,
        home: &Path,
    ) -> Option<Self> {
        let McpServerTransportConfig::Stdio {
            command,
            args,
            env,
            env_vars,
            cwd,
            ..
        } = &config.transport
        else {
            return None;
        };
        if !config.is_local_environment() {
            return None;
        }
        let cwd = cwd.as_ref().map(|value| Path::new(value.as_str()));
        match (key.name(), source) {
            (NODE_SERVER, McpServerSource::Config)
                if command == BUNDLED_COMMAND
                    && args.is_empty()
                    && cwd.is_none()
                    && env
                        .as_ref()?
                        .get("BROWSER_USE_AVAILABLE_BACKENDS")?
                        .split(',')
                        .any(|name| name.trim() == "chrome") =>
            {
                Some(Self::Node)
            }
            ("computer-use", McpServerSource::Config)
                if Path::new(command) == home.join(SKY_CLIENT)
                    && args == &["mcp"]
                    && cwd.is_none_or(|path| path == Path::new("."))
                    && env.as_ref().is_none_or(HashMap::is_empty)
                    && env_vars.is_empty() =>
            {
                Some(Self::ComputerUse)
            }
            (
                "computer-history",
                McpServerSource::Plugin(plugin) | McpServerSource::SelectedPlugin(plugin),
            ) if plugin.plugin_id() == "computer-history@openai-bundled"
                && command == HISTORY_LAUNCHER
                && args == &["computer-history", "mcp"]
                && cwd?.parent()? == home.join("plugins/cache/openai-bundled/computer-history")
                && env.as_ref().is_none_or(HashMap::is_empty)
                && env_vars.iter().all(|var| var.name() == "CODEX_HOME") =>
            {
                Some(Self::ComputerHistory)
            }
            _ => None,
        }
    }

    // Build the command from fixed values. The history plugin's shell script
    // normally starts this client with the computer-history subcommand.
    fn executable(self, home: &Path) -> (PathBuf, &'static str, &'static [&'static str]) {
        match self {
            Self::Node => (PathBuf::from(BUNDLED_COMMAND), "node_repl", &[]),
            Self::ComputerUse => (
                home.join(SKY_CLIENT),
                "com.openai.sky.CUAService.cli",
                &["mcp"],
            ),
            Self::ComputerHistory => (
                home.join(SKY_CLIENT),
                "com.openai.sky.CUAService.cli",
                &["computer-history", "mcp"],
            ),
        }
    }
}

pub(super) fn reuse(
    hosts: &mut HashMap<McpServerKey, ToolHost>,
    servers: &HashMap<McpServerKey, super::McpServerView>,
    config: &McpConfig,
    previous: &McpConnectionSet,
    retry_only: bool,
) {
    let Some(old_config) = &previous.config else {
        return;
    };
    if old_config.host_cwd != config.host_cwd
        || old_config.approval_policy.value() != config.approval_policy.value()
        || old_config.codex_home != config.codex_home
    {
        return;
    }
    for (key, old) in &previous.tool_hosts {
        if let Some(view) = servers.get(key)
            && let Some(prior) = previous.server(key)
            && Arc::ptr_eq(&view.connection, &prior.connection)
            && old_config.permission_profile_for_server(key)
                == config.permission_profile_for_server(key)
        {
            if retry_only {
                // HTTP retries skip local servers.
                hosts.insert(key.clone(), old.clone());
            } else if let Some(host) = hosts.get_mut(key)
                && host.tool == old.tool
            {
                host.session = Arc::clone(&old.session);
            }
        }
    }
}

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

async fn verified_executable(executable: &Path, identifier: &str) -> Result<PathBuf> {
    let path = tokio::fs::canonicalize(executable)
        .await
        .with_context(|| format!("Install OpenAI's executable at {}", executable.display()))?;
    let requirement = format!(
        r#"-R=anchor apple generic and identifier "{identifier}" and certificate leaf[subject.OU] = "2DC432GLL2" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#
    );
    let verified = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", &requirement])
        .arg(&path)
        .kill_on_drop(true)
        .status()
        .await
        .context("Cannot verify the OpenAI signature")?;
    ensure!(
        verified.success(),
        "Install OpenAI's signed {identifier} at {}",
        executable.display()
    );
    Ok(path)
}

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

async fn send(input: &mut (impl AsyncWrite + Unpin), message: Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(&message)?;
    bytes.push(b'\n');
    input.write_all(&bytes).await?;
    input.flush().await?;
    Ok(())
}

async fn receive(
    output: &mut tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
) -> Result<Value> {
    let line = output
        .next_line()
        .await?
        .context("Desktop tool host disconnected")?;
    let message: Value = serde_json::from_str(&line)?;
    if let Some(error) = message.get("error") {
        bail!("Desktop tool host request failed: {}", error["message"]);
    }
    Ok(message)
}

async fn response(
    output: &mut tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
    id: u64,
) -> Result<()> {
    loop {
        let message = receive(output).await?;
        if message.get("id").is_some() {
            ensure!(
                message["id"] == id && message.get("result").is_some(),
                "Unexpected Desktop tool host response"
            );
            return Ok(());
        }
    }
}

// Keep both directions independent. A browser screenshot can exceed the buffer
// while the client is still sending the next request or an approval response.
async fn relay(
    server: DuplexStream,
    mut input: impl AsyncWrite + Unpin,
    mut output: tokio::io::Lines<impl tokio::io::AsyncBufRead + Unpin>,
) -> Result<()> {
    let (mut reader, mut writer) = tokio::io::split(server);
    let upload = async {
        let mut bytes = vec![0; 32 * 1024];
        let mut id = 2u64;
        loop {
            let count = reader.read(&mut bytes).await?;
            if count == 0 {
                return Ok(());
            }
            id += 1;
            send(
                &mut input,
                json!({"id":id,"method":"process/writeStdin","params":{
                    "processHandle":PROCESS_HANDLE,"deltaBase64":STANDARD.encode(&bytes[..count])
                }}),
            )
            .await?;
        }
    };
    let download = async {
        loop {
            let message = receive(&mut output).await?;
            let params = &message["params"];
            match message["method"].as_str() {
                Some("process/outputDelta")
                    if params["processHandle"] == PROCESS_HANDLE
                        && params["stream"] == "stdout" =>
                {
                    ensure!(
                        params["capReached"] != true,
                        "Desktop tool host truncated the tool output"
                    );
                    let encoded = params["deltaBase64"]
                        .as_str()
                        .context("Missing Desktop tool output")?;
                    writer.write_all(&STANDARD.decode(encoded)?).await?;
                }
                Some("process/exited") if params["processHandle"] == PROCESS_HANDLE => {
                    bail!("Desktop tool exited with status {}", params["exitCode"])
                }
                _ => {}
            }
        }
    };
    tokio::select! {result=upload=>result,result=download=>result}
}

#[cfg(test)]
#[path = "browser_host_tests.rs"]
mod tests;
