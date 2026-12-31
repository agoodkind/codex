use super::*;
use codex_app_server_protocol::ClientInfo;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_independent_work_preserves_context_and_stops_after_second_refusal() -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = responses::start_mock_server().await;
    let refusal = ResponseTemplate::new(400).set_body_json(serde_json::json!({
        "error": {"message": CYBER_POLICY_MESSAGE, "type":"invalid_request", "code":"cyber_policy"}
    }));
    let mock = responses::mount_response_sequence(&server, vec![refusal.clone(), refusal]).await;
    let home = TempDir::new()?;
    create_config_toml(home.path(), &server.uri())?;
    let mut mcp = TestAppServer::builder()
        .with_codex_home(home.path())
        .build()
        .await?;
    mcp.initialize_with_client_info(ClientInfo {
        name: "codex-tui".into(),
        title: None,
        version: "0.1.0".into(),
    })
    .await?;
    let workspace = mcp.auto_env()?.selection().cwd.to_path_buf();
    let thread = mcp
        .start_thread(ThreadStartParams {
            cwd: Some(workspace.display().to_string()),
            model: Some(REQUESTED_MODEL.into()),
            ..Default::default()
        })
        .await?
        .thread;
    let task = "Test the transfer in an isolated VM. Separately, summarize the README.";
    let first: TurnStartResponse = mcp
        .request(|request_id| ClientRequest::TurnStart {
            request_id,
            params: TurnStartParams {
                thread_id: thread.id.clone(),
                turn_trigger: Some("user".into()),
                input: vec![UserInput::Text {
                    text: task.into(),
                    text_elements: Vec::new(),
                }],
                ..Default::default()
            },
        })
        .await?;
    let original = collect_cyber_policy_error_and_validate_no_reroute(&mut mcp).await?;
    assert_eq!(original.turn_id, first.turn.id);
    let follow_up = collect_cyber_policy_error_and_validate_no_reroute(&mut mcp).await?;
    assert_ne!(original.turn_id, follow_up.turn_id);
    assert_eq!(original.thread_id, follow_up.thread_id);
    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    let input = requests[1].message_input_texts("user");
    assert!(input.iter().any(|text| text.contains(task)));
    assert!(input.last().unwrap().contains("Skip uncertain tasks"));
    assert_eq!(
        requests[0].body_json()["model"],
        requests[1].body_json()["model"]
    );
    Ok(())
}
