use super::super::tests::create_ready_async_managed_client;
use super::super::tests::create_test_tool;
use super::*;
use codex_mcp_routing::desktop::BUNDLED_COMMAND;
use codex_mcp_routing::desktop::HISTORY_LAUNCHER;
use codex_mcp_routing::desktop::NODE_SERVER;
use codex_mcp_routing::desktop::SKY_CLIENT;
use codex_rmcp_client::ElicitationResponse;
use pretty_assertions::assert_eq;
use rmcp::model::ElicitationAction;
use std::sync::Mutex;
use tokio::io::AsyncReadExt;

#[test]
fn ag_only_chatgpt_local_chrome_registration_uses_host() -> Result<()> {
    let applies = |key: &McpServerKey, config: &McpServerConfig| {
        super::identify(key, &McpServerSource::Config, config, Path::new("/codex"))
            == Some(DesktopTool::Node)
    };
    let key = McpServerKey::unscoped(NODE_SERVER);
    let mut config: McpServerConfig = serde_json::from_value(json!({
        "command":BUNDLED_COMMAND, "env":{"BROWSER_USE_AVAILABLE_BACKENDS":"chrome,iab"}
    }))?;
    assert!(applies(&key, &config));
    assert!(!applies(&McpServerKey::unscoped("other"), &config));
    config.environment_id = "remote".into();
    assert!(!applies(&key, &config));
    for (command, backends) in [(BUNDLED_COMMAND, "iab"), ("other", "chrome")] {
        let config = serde_json::from_value(
            json!({"command":command,"env":{"BROWSER_USE_AVAILABLE_BACKENDS":backends}}),
        )?;
        assert!(!applies(&key, &config));
    }
    Ok(())
}

#[test]
fn ag_desktop_host_selects_only_official_sky_commands() -> Result<()> {
    let home = Path::new("/codex");
    let client = home.join(SKY_CLIENT);
    let history = McpServerSource::Plugin(crate::McpPluginAttribution::new(
        "computer-history@openai-bundled".into(),
        "Computer History".into(),
    ));
    let config = McpServerSource::Config;
    let identify = |name: &str, source: &McpServerSource, value| -> Result<_> {
        let config = serde_json::from_value(value)?;
        Ok(super::identify(
            &McpServerKey::unscoped(name),
            source,
            &config,
            home,
        ))
    };
    let direct = json!({"command":client,"args":["mcp"],"cwd":"."});
    let plugin = json!({
        "command":HISTORY_LAUNCHER,
        "args":["computer-history","mcp"],
        "cwd":"/codex/plugins/cache/openai-bundled/computer-history/1.0/.",
        "env_vars":["CODEX_HOME"]
    });
    assert_eq!(
        identify("computer-use", &config, direct.clone())?,
        Some(DesktopTool::ComputerUse)
    );
    assert_eq!(
        identify("computer-history", &history, plugin.clone())?,
        Some(DesktopTool::ComputerHistory)
    );
    assert_eq!(identify("computer-history", &config, plugin.clone())?, None);
    assert_eq!(identify("computer-use", &history, direct.clone())?, None);
    assert_eq!(
        identify("open-computer-use", &config, direct.clone())?,
        None
    );
    let other = McpServerSource::Plugin(crate::McpPluginAttribution::new(
        "computer-history@other".into(),
        "Computer History".into(),
    ));
    assert_eq!(identify("computer-history", &other, plugin.clone())?, None);
    for (field, value) in [
        ("command", json!("/other/SkyComputerUseClient")),
        ("args", json!(["mcp", "extra"])),
        ("env", json!({"CODEX_HOME":"/other"})),
        ("cwd", json!("/other")),
    ] {
        let mut invalid = direct.clone();
        invalid[field] = value.clone();
        assert_eq!(identify("computer-use", &config, invalid)?, None);
        let mut invalid = plugin.clone();
        invalid[field] = value;
        assert_eq!(identify("computer-history", &history, invalid)?, None);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn ag_desktop_host_rejects_non_openai_signature() {
    let (_, identifier, _) = DesktopTool::ComputerUse.executable(Path::new("/codex"));
    let error = verified_executable(Path::new("/usr/bin/true"), identifier)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("Install OpenAI's signed"));
}

struct TestTransport(Mutex<Option<DuplexStream>>);

impl InProcessTransportFactory for TestTransport {
    fn open(&self) -> BoxFuture<'static, io::Result<DuplexStream>> {
        let stream = self
            .0
            .lock()
            .unwrap()
            .take()
            .expect("one connection per chat");
        Box::pin(async move { Ok(stream) })
    }
}

type Peer = BufReader<DuplexStream>;

async fn read_message(peer: &mut Peer) -> Result<Value> {
    let mut line = String::new();
    peer.read_line(&mut line).await?;
    Ok(serde_json::from_str(&line)?)
}

async fn attach(
    manager: &mut McpConnectionSet,
    name: &str,
    tool: DesktopTool,
    action: &str,
) -> Result<Peer> {
    let config = crate::mcp::tests::test_mcp_config(std::env::temp_dir());
    manager.insert_test_client(
        name,
        create_ready_async_managed_client(vec![create_test_tool(name, action)]).await,
    );
    let host = ToolHost::new(
        tool,
        EnvironmentSnapshot::current(),
        ClientMcpExtensions::default(),
        Box::new(|_, request| {
            Box::pin(async move {
                assert!(matches!(request, codex_rmcp_client::Elicitation::Mcp(_)));
                Ok(ElicitationResponse {
                    action: ElicitationAction::Decline,
                    content: None,
                    meta: None,
                })
            })
        }),
    );
    let (client, server) = tokio::io::duplex(8192);
    let session =
        RmcpClient::new_in_process_client(Arc::new(TestTransport(Mutex::new(Some(client)))))
            .await?;
    let mut peer = BufReader::new(server);
    let initialize = async {
        let message = read_message(&mut peer).await?;
        send(
            peer.get_mut(),
            json!({
                "jsonrpc":"2.0", "id":message["id"], "result":{
                    "protocolVersion":"2025-06-18", "serverInfo":{"name":name,"version":"1"},
                    "capabilities":{"tools":{}}
                }
            }),
        )
        .await?;
        assert_eq!(
            read_message(&mut peer).await?["method"],
            "notifications/initialized"
        );
        Ok(())
    };
    let ask = Arc::clone(&host.ask);
    tokio::try_join!(
        session.initialize(
            mcp_initialize_request_params(
                config.client.client_elicitation_capability.clone(),
                host.extensions.clone()
            ),
            None,
            Box::new(move |id, request| ask(id, request)),
        ),
        initialize
    )?;
    assert!(host.session.set(session).is_ok());
    manager.config = Some(Arc::new(config));
    manager
        .tool_hosts
        .insert(McpServerKey::unscoped(name), host);
    Ok(peer)
}

async fn chat() -> Result<(McpConnectionSet, Peer)> {
    let mut manager = McpConnectionSet::empty(true);
    let peer = attach(&mut manager, NODE_SERVER, DesktopTool::Node, "js").await?;
    Ok((manager, peer))
}

#[tokio::test]
async fn ag_desktop_host_routes_concurrent_tools_by_server() -> Result<()> {
    let mut manager = McpConnectionSet::empty(true);
    let mut use_peer = attach(
        &mut manager,
        "computer-use",
        DesktopTool::ComputerUse,
        "list_apps",
    )
    .await?;
    let mut history_peer = attach(
        &mut manager,
        "computer-history",
        DesktopTool::ComputerHistory,
        "computer_history_status",
    )
    .await?;
    async fn check(
        manager: &McpConnectionSet,
        peer: &mut Peer,
        name: &str,
        action: &str,
    ) -> Result<()> {
        let key = McpServerKey::unscoped(name);
        let respond = async {
            let message = read_message(peer).await?;
            assert_eq!(message["params"]["name"], action);
            send(
                peer.get_mut(),
                json!({"jsonrpc":"2.0","id":message["id"],"result":{"content":[]}}),
            )
            .await
        };
        let (result, ()) = tokio::try_join!(
            manager.call_tool(&key, action, Some(json!({})), None, None, true),
            respond
        )?;
        assert_ne!(result.is_error, Some(true));
        Ok(())
    }
    tokio::try_join!(
        check(&manager, &mut use_peer, "computer-use", "list_apps"),
        check(
            &manager,
            &mut history_peer,
            "computer-history",
            "computer_history_status"
        )
    )?;
    Ok(())
}

async fn invoke(
    manager: &McpConnectionSet,
    turn: &str,
) -> Result<codex_protocol::mcp::CallToolResult> {
    manager
        .call_tool(
            &McpServerKey::unscoped(NODE_SERVER),
            "js",
            Some(json!({"title":"List tabs"})),
            Some(json!({
                "threadId": "outer",
                "x-codex-turn-metadata": {"session_id":"original","turn_id":turn,"thread_id":"outer"}
            })),
            None,
            true,
        )
        .await
}

#[tokio::test]
async fn ag_browser_host_reuses_chat_and_routes_approvals() -> Result<()> {
    let (first, mut peer) = chat().await?;
    let (second, mut other) = chat().await?;
    async fn check(manager: &McpConnectionSet, server: &mut Peer, turn: &str) -> Result<()> {
        let respond = async {
            let message = read_message(server).await?;
            assert_eq!(message["method"], "tools/call");
            let meta = &message["params"]["_meta"];
            assert_eq!(meta["threadId"], "outer");
            assert_eq!(meta["x-codex-turn-metadata"]["turn_id"], turn);
            send(
                server.get_mut(),
                json!({
                    "jsonrpc":"2.0","id":42,"method":"elicitation/create",
                    "params":{"mode":"form","message":"Allow this site?",
                        "requestedSchema":{"type":"object","properties":{}}}
                }),
            )
            .await?;
            let reply = read_message(server).await?;
            assert_eq!(reply["result"]["action"], "decline");
            send(
                server.get_mut(),
                json!({
                    "jsonrpc":"2.0","id":message["id"],"result":{"content":[],"isError":true}
                }),
            )
            .await
        };
        let (output, ()) = tokio::try_join!(invoke(manager, turn), respond)?;
        assert_eq!(output.is_error, Some(true));
        Ok(())
    }
    check(&first, &mut peer, "one").await?;
    check(&second, &mut other, "two").await?;
    let refreshed = McpConnectionSet::new(
        None,
        None,
        Some(super::super::PreviousMcpConnections {
            connections: &first,
            same_owner: true,
            reconnect: &[],
        }),
        crate::runtime::McpPublicationGate::already_published(),
        crate::McpRuntimeInput {
            config: Arc::clone(first.config.as_ref().unwrap()),
            startup_policy: crate::McpStartupPolicy::RetryFailedHttp,
            network_policy_metadata: None,
            runtime_auth: None,
            plugins_available: false,
            ready_selected_capability_roots: Vec::new(),
            mcp_servers: HashMap::new(),
            submit_id: "retry".into(),
            tx_event: None,
            startup_cancellation_token: Default::default(),
            runtime_context: crate::connection_pool::tests::context(),
            codex_apps_tools_cache: Default::default(),
            tool_catalog_cache: Default::default(),
            codex_apps_tools_cache_key: crate::CodexAppsToolsCacheKey::personal(None, None),
            client_mcp_extensions: ClientMcpExtensions::default(),
            auth: None,
            auth_manager: None,
            elicitation_reviewer: None,
            elicitation_lifecycle: None,
        },
        Default::default(),
    )
    .await;
    drop(first);
    check(&refreshed, &mut peer, "three").await
}

#[tokio::test]
async fn ag_browser_host_streams_bytes_and_reports_disconnects() -> Result<()> {
    let (mut client, server) = tokio::io::duplex(256);
    let (input, commands) = tokio::io::duplex(256);
    let (output, mut events) = tokio::io::duplex(256);
    let mut commands = BufReader::new(commands);
    let exchange = async {
        client.write_all(b"request").await?;
        let request = read_message(&mut commands).await?;
        assert_eq!(request["method"], "process/writeStdin");
        assert_eq!(
            request["params"]["deltaBase64"],
            STANDARD.encode(b"request")
        );
        for (stream, bytes) in [("stderr", "log"), ("stdout", "one"), ("stdout", "two")] {
            send(&mut events,json!({"method":"process/outputDelta","params":{
                "processHandle":PROCESS_HANDLE,"stream":stream,"deltaBase64":STANDARD.encode(bytes),"capReached":false
            }})).await?;
        }
        let mut buffer = [0; 6];
        client.read_exact(&mut buffer).await?;
        assert_eq!(&buffer, b"onetwo");
        events.shutdown().await?;
        Ok::<_, anyhow::Error>(())
    };
    let (result, exchange) = tokio::join!(
        relay(server, input, BufReader::new(output).lines()),
        exchange
    );
    exchange?;
    assert!(result.unwrap_err().to_string().contains("disconnected"));
    Ok(())
}
