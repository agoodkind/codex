use super::super::tests::create_ready_async_managed_client;
use super::super::tests::create_test_tool;
use super::*;
use codex_rmcp_client::ElicitationResponse;
use pretty_assertions::assert_eq;
use rmcp::model::ElicitationAction;
use std::sync::Mutex;
use tokio::io::AsyncReadExt;

#[test]
fn ag_only_chatgpt_local_chrome_registration_uses_host() -> Result<()> {
    let key = McpServerKey::unscoped(SERVER);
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

async fn chat() -> Result<(McpConnectionSet, Peer)> {
    let mut manager = McpConnectionSet::empty(true);
    let config = crate::mcp::tests::test_mcp_config(std::env::temp_dir());
    manager.insert_test_client(
        SERVER,
        create_ready_async_managed_client(vec![create_test_tool(SERVER, "js")]).await,
    );
    let host = BrowserHost::new(
        McpServerKey::unscoped(SERVER),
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
                    "protocolVersion":"2025-06-18", "serverInfo":{"name":SERVER,"version":"1"},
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
    manager.browser_host = Some(host);
    Ok((manager, peer))
}

async fn invoke(
    manager: &McpConnectionSet,
    turn: &str,
) -> Result<codex_protocol::mcp::CallToolResult> {
    manager
        .call_tool(
            &McpServerKey::unscoped(SERVER),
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
                "processHandle":SERVER,"stream":stream,"deltaBase64":STANDARD.encode(bytes),"capReached":false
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
