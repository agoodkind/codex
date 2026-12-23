//! [ag] OpenAI's app server launches ChatGPT's local Chrome tool. The fork owns
//! the MCP session, including tool admission, approvals, and turn cleanup.

use super::ManagedClient;
use super::McpConnectionSet;
use crate::McpConfig;
use crate::McpServerKey;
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

const SERVER: &str = "node_repl";
const BUNDLED_COMMAND: &str = "/Applications/ChatGPT.app/Contents/Resources/cua_node/bin/node_repl";
const REQUIREMENT: &str = r#"-R=anchor apple generic and identifier "codex" and certificate leaf[subject.OU] = "2DC432GLL2" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"#;

pub(super) fn applies(key: &McpServerKey, config: &McpServerConfig) -> bool {
    let McpServerTransportConfig::Stdio {
        command,
        args,
        env: Some(env),
        cwd: None,
        ..
    } = &config.transport
    else {
        return false;
    };
    key.name() == SERVER
        && config.is_local_environment()
        && command == BUNDLED_COMMAND
        && args.is_empty()
        && env
            .get("BROWSER_USE_AVAILABLE_BACKENDS")
            .is_some_and(|names| names.split(',').any(|name| name.trim() == "chrome"))
}

#[derive(Clone)]
pub(super) struct BrowserHost {
    pub(super) key: McpServerKey,
    environment: EnvironmentSnapshot,
    extensions: ClientMcpExtensions,
    ask: Arc<SendElicitation>,
    session: Arc<OnceCell<RmcpClient>>,
}

impl BrowserHost {
    pub(super) fn new(
        key: McpServerKey,
        environment: EnvironmentSnapshot,
        extensions: ClientMcpExtensions,
        ask: SendElicitation,
    ) -> Self {
        Self {
            key,
            environment,
            extensions,
            ask: Arc::new(ask),
            session: Arc::default(),
        }
    }

    pub(super) fn reuse(&mut self, old: &Self) {
        self.session = Arc::clone(&old.session);
    }

    async fn connect(&self, config: &McpConfig) -> Result<RmcpClient> {
        let registration = config
            .mcp_server_catalog
            .server(&self.key)
            .context("Missing browser MCP registration")?;
        let McpServerTransportConfig::Stdio { env, env_vars, .. } =
            &registration.config().transport
        else {
            bail!("ChatGPT requires a local browser tool process")
        };
        let overrides = env.as_ref().map(|vars| {
            vars.iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect()
        });
        let environment =
            codex_rmcp_client::local_mcp_environment(&self.environment, overrides, env_vars)?;
        let transport = BrowserTransport {
            home: config.codex_home.clone(),
            cwd: config.host_cwd.to_path_buf(),
            environment: environment
                .into_iter()
                .map(|(name, value)| {
                    Ok((
                        name.into_string()
                            .map_err(|_| anyhow::anyhow!("Invalid browser variable name"))?,
                        value
                            .into_string()
                            .map_err(|_| anyhow::anyhow!("Invalid browser variable value"))?,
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

/// The client for one server. Chrome calls use the chat's own browser session.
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
        let browser_host = self.connections.browser_host.as_ref();
        let Some(host) = browser_host.filter(|host| &host.key == self.key) else {
            return self
                .client
                .call_tool(name, arguments, metadata, options, admit)
                .await;
        };
        let config = self
            .connections
            .config
            .as_ref()
            .context("Missing browser MCP configuration")?;
        if name == "turn_ended" && host.session.get().is_none() {
            admit()?;
            return Ok(CallToolResult::success(Vec::new()));
        }
        let start = tokio::time::Instant::now();
        let connect = host.session.get_or_try_init(|| host.connect(config));
        let limit = match options.timeout {
            ToolCallTimeout::Overall(limit) => limit,
            ToolCallTimeout::PerRequest { initial, .. } => Some(initial),
        };
        let session = match limit {
            Some(limit) => tokio::time::timeout(limit, connect)
                .await
                .context("Chrome tool host startup timed out")??,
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
struct BrowserTransport {
    home: PathBuf,
    cwd: PathBuf,
    environment: HashMap<String, String>,
}

impl InProcessTransportFactory for BrowserTransport {
    fn open(&self) -> BoxFuture<'static, io::Result<DuplexStream>> {
        let transport = self.clone();
        Box::pin(async move { transport.start().await.map_err(io::Error::other) })
    }
}

impl BrowserTransport {
    async fn start(self) -> Result<DuplexStream> {
        let executable = self.home.join("packages/standalone/current/bin/codex");
        let path = tokio::fs::canonicalize(&executable)
            .await
            .with_context(|| {
                format!(
                    "Install OpenAI's standalone Codex CLI at {}",
                    executable.display()
                )
            })?;
        let verified = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", REQUIREMENT])
            .arg(&path)
            .kill_on_drop(true)
            .status()
            .await
            .context("Cannot verify the OpenAI CLI signature")?;
        ensure!(
            verified.success(),
            "Install a signed OpenAI Codex CLI at {}",
            executable.display()
        );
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
            .context("Cannot start the Chrome tool host")?;
        let mut input = child.stdin.take().context("Missing app server input")?;
        let mut output =
            BufReader::new(child.stdout.take().context("Missing app server output")?).lines();
        send(
            &mut input,
            json!({"id":1, "method":"initialize","params":{
                "clientInfo":{"name":"codex_fork_browser","version":codex_build_info::runtime_version()},
                "capabilities":{"experimentalApi":true}
            }}),
        )
        .await?;
        response(&mut output, 1).await?;
        send(&mut input, json!({"method":"initialized","params":{}})).await?;
        // Only the fixed ChatGPT tool can use this private stdio connection.
        send(&mut input,json!({"id":2, "method":"process/spawn","params":{
            "processHandle":SERVER,"command":[BUNDLED_COMMAND],"cwd":self.cwd,"env":self.environment,
            "streamStdin":true,"streamStdoutStderr":true,"outputBytesCap":null,"timeoutMs":null
        }})).await?;
        response(&mut output, 2).await?;
        let (client, server) = tokio::io::duplex(64 * 1024);
        tokio::spawn(async move {
            if let Err(error) = relay(server, input, output).await {
                tracing::warn!("Chrome tool host stopped: {error:#}");
            }
            // Closing stdin lets the app server terminate its connection-owned tool.
            if tokio::time::timeout(Duration::from_secs(5), child.wait())
                .await
                .is_err()
            {
                tracing::warn!("Chrome tool host did not exit after EOF");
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
        .context("Chrome tool host disconnected")?;
    let message: Value = serde_json::from_str(&line)?;
    if let Some(error) = message.get("error") {
        bail!("Chrome tool host request failed: {}", error["message"]);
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
                "Unexpected Chrome tool host response"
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
                    "processHandle":SERVER,"deltaBase64":STANDARD.encode(&bytes[..count])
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
                    if params["processHandle"] == SERVER && params["stream"] == "stdout" =>
                {
                    ensure!(
                        params["capReached"] != true,
                        "Chrome host truncated the tool output"
                    );
                    let encoded = params["deltaBase64"]
                        .as_str()
                        .context("Missing Chrome tool output")?;
                    writer.write_all(&STANDARD.decode(encoded)?).await?;
                }
                Some("process/exited") if params["processHandle"] == SERVER => {
                    bail!("Chrome tool exited with status {}", params["exitCode"])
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
