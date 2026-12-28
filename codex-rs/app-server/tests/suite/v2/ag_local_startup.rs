use anyhow::Result;
use app_test_support::ChatGptAuthFixture;
use app_test_support::TestAppServer;
use app_test_support::create_fake_rollout;
use app_test_support::rollout_path;
use app_test_support::write_chatgpt_auth;
use app_test_support::write_models_cache;
use codex_app_server_protocol::ClientInfo;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::ThreadStartParams;
use codex_config::types::AuthCredentialsStoreMode;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::time::Duration;
use tempfile::TempDir;
use tokio::time::timeout;
use wiremock::MockServer;

async fn request(
    server: &mut TestAppServer,
    id: &str,
    method: &str,
    params: Value,
) -> Result<Value> {
    let id = RequestId::String(id.into());
    server
        .send_jsonrpc_message(JSONRPCMessage::Request(JSONRPCRequest {
            id: id.clone(),
            method: method.into(),
            params: Some(params),
            trace: None,
        }))
        .await?;
    Ok(server.read_stream_until_response_message(id).await?.result)
}

#[tokio::test]
async fn ag_local_startup_checks_history_and_saves_a_chat_before_its_first_turn() -> Result<()> {
    timeout(Duration::from_secs(60), local_startup()).await?
}

async fn local_startup() -> Result<()> {
    // The local service rejects every request, including workspace discovery.
    let backend = MockServer::start().await;
    let home = TempDir::new()?;
    std::fs::write(
        home.path().join("config.toml"),
        format!(
            "chatgpt_base_url = '{0}/backend-api'\nopenai_base_url = '{0}/backend-api/codex'\ncli_auth_credentials_store = 'file'\n",
            backend.uri()
        ),
    )?;
    write_models_cache(home.path()).await?;
    write_chatgpt_auth(
        home.path(),
        ChatGptAuthFixture::new("test-token")
            .account_id("selected")
            .chatgpt_account_id("selected")
            .chatgpt_user_id("alice")
            .plan_type("pro"),
        AuthCredentialsStoreMode::File,
    )?;
    let timestamp = "2025-01-05T12-00-00";
    let other = create_fake_rollout(
        home.path(),
        timestamp,
        "2025-01-05T12:00:00Z",
        "Private message",
        Some("openai"),
        None,
    )?;
    let path = rollout_path(home.path(), timestamp, &other);
    let contents = std::fs::read_to_string(&path)?;
    let (first, rest) = contents.split_once('\n').unwrap();
    let mut first: Value = serde_json::from_str(first)?;
    first["payload"]["account_scoped"] = json!(true);
    first["payload"]["creator_user_id"] = json!("alice");
    first["payload"]["creator_account_id"] = json!("other");
    std::fs::write(&path, format!("{first}\n{rest}"))?;

    let mut server = TestAppServer::builder()
        .with_codex_home(home.path())
        .with_env_overrides(&[("OPENAI_API_KEY", None), ("CODEX_API_KEY", None)])
        .build()
        .await?;
    server
        .initialize_with_client_info(ClientInfo {
            name: "codex-tui".into(),
            title: None,
            version: "1".into(),
        })
        .await?;
    let cached = request(
        &mut server,
        "local-startup-account-1",
        "account/read",
        json!({}),
    )
    .await?;
    assert_eq!(cached["userId"], "alice");
    assert!(cached["workspaceRouting"].is_null());
    let error = request(&mut server, "startup-account-1", "account/read", json!({}))
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("workspace routing discovery failed"),
        "{error}"
    );

    for method in ["thread/read", "thread/resume"] {
        let denied = request(&mut server, method, method, json!({"threadId":other}))
            .await
            .unwrap_err();
        assert!(denied.to_string().contains("original account"), "{denied}");
    }
    let thread = server
        .start_thread(ThreadStartParams::default())
        .await?
        .thread;
    let saved = request(
        &mut server,
        "offline-save-1",
        "thread/read",
        json!({"threadId":thread.id}),
    )
    .await?;
    assert_eq!(saved["thread"]["id"], thread.id);
    assert!(saved["thread"]["turns"].as_array().unwrap().is_empty());
    let blocked = request(
        &mut server,
        "queued-turn",
        "turn/start",
        json!({
            "threadId": thread.id,
            "clientUserMessageId": "offline-test",
            "input": [{"type":"text", "text":"pending"}],
        }),
    )
    .await
    .unwrap_err();
    assert!(
        blocked.to_string().contains("original account"),
        "{blocked}"
    );
    let page = request(
        &mut server,
        "picker",
        "thread/list",
        json!({
            "currentAccountOnly": true,
            "useStateDbOnly": true,
            "sourceKinds": ["cli", "vscode"],
            "archived": false,
        }),
    )
    .await?;
    let rows = page["data"].as_array().unwrap();
    assert!(!rows.iter().any(|row| row["id"] == other));
    assert!(
        rows.iter()
            .any(|row| row["id"] == thread.id && row["preview"] == "Queued message"),
        "{page}"
    );
    let resumed = request(
        &mut server,
        "resume-own",
        "thread/resume",
        json!({"threadId":thread.id, "excludeTurns":true}),
    )
    .await?;
    assert_eq!(resumed["thread"]["id"], thread.id);
    Ok(())
}
