//! [ag] Operator selections apply to the active turn and later turns.

use super::*;
use codex_app_server_protocol::AgentMessageDeltaNotification;
use codex_app_server_protocol::TurnModelSwitchParams;
use codex_app_server_protocol::TurnModelSwitchResponse;
use codex_app_server_protocol::TurnModelSwitchSettings;
use codex_app_server_protocol::TurnSteerParams;
use codex_app_server_protocol::TurnSteerResponse;
use core_test_support::streaming_sse::StreamingSseChunk;
use core_test_support::streaming_sse::start_streaming_sse_server;
use pretty_assertions::assert_eq;
use test_case::test_case;
use tokio::sync::oneshot;

async fn switch_model(
    app: &mut TestAppServer,
    turn_id: &str,
    settings: TurnModelSwitchSettings,
) -> Result<()> {
    let _: TurnModelSwitchResponse = app
        .request(|request_id| ClientRequest::TurnModelSwitch {
            request_id,
            params: TurnModelSwitchParams {
                turn_id: turn_id.to_owned(),
                settings,
            },
        })
        .await?;
    Ok(())
}

async fn expect_rejection(
    app: &mut TestAppServer,
    thread_id: &str,
    turn_id: &str,
    mut settings: Value,
) -> Result<()> {
    settings["threadId"] = json!(thread_id);
    let params = json!({"turnId": turn_id, "settings": settings});
    let id = app.send_request("turn/model/switch", Some(params)).await?;
    let rejected = timeout(
        DEFAULT_TIMEOUT,
        app.read_stream_until_error_message(RequestId::Integer(id)),
    )
    .await??;
    assert_eq!(rejected.error.code, -32600);
    Ok(())
}

async fn expect_completion(app: &mut TestAppServer, turn_id: &str) -> Result<()> {
    let completed: TurnCompletedNotification =
        timeout(DEFAULT_TIMEOUT, app.read_notification("turn/completed")).await??;
    assert_eq!(completed.turn.id, turn_id);
    assert_eq!(completed.turn.status, TurnStatus::Completed);
    Ok(())
}

fn partial_reply(gate: oneshot::Receiver<()>) -> Vec<StreamingSseChunk> {
    vec![
        StreamingSseChunk {
            gate: None,
            body: responses::sse(vec![
                responses::ev_response_created("first"),
                responses::ev_message_item_added("pending", ""),
                responses::ev_output_text_delta("Starting"),
            ]),
        },
        StreamingSseChunk {
            gate: Some(gate),
            body: responses::sse(vec![
                responses::ev_assistant_message("pending", "Starting"),
                responses::ev_completed("first"),
            ]),
        },
    ]
}

async fn start_streaming_turn(app: &mut TestAppServer) -> Result<(String, String)> {
    let thread = app.start_thread(ThreadStartParams::default()).await?.thread;
    let turn_id = start_turn(app, &thread.id).await?;
    let delta: AgentMessageDeltaNotification = timeout(
        DEFAULT_TIMEOUT,
        app.read_notification("item/agentMessage/delta"),
    )
    .await??;
    assert_eq!(delta.delta, "Starting");
    Ok((thread.id, turn_id))
}

#[tokio::test]
async fn ag_switch_provider_restarts_a_streaming_reply_without_another_prompt() -> Result<()> {
    // Keep the first provider's final answer open until the other provider finishes.
    let (release, gate) = oneshot::channel();
    let (original, _) = start_streaming_sse_server(vec![partial_reply(gate)]).await;
    let other = responses::start_mock_server().await;
    let requests = responses::mount_sse_once(
        &other,
        responses::sse(vec![
            responses::ev_response_created("second"),
            responses::ev_assistant_message("answer", "Finished"),
            responses::ev_completed("second"),
        ]),
    )
    .await;
    let home = TempDir::new()?;
    MockResponsesConfig::new(original.uri())
        .with_model(MODEL_A)
        .with_provider_config(&format!(
            r#"env_key = "PERSONAL_TEST_KEY"
discover_models = false
models = [{{id = "{MODEL_A}"}}]"#
        ))
        .with_extra_config(&format!(
            r#"[model_providers.work]
name = "Work"
base_url = "{}/v1"
env_key = "WORK_TEST_KEY"
discover_models = false
models = [{{id = "{MODEL_A}"}}]"#,
            other.uri()
        ))
        .write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .with_env_overrides(&[
            ("PERSONAL_TEST_KEY", Some("personal-fixture")),
            ("WORK_TEST_KEY", Some("work-fixture")),
        ])
        .build_initialized_with_timeout(DEFAULT_TIMEOUT)
        .await?;
    let (thread_id, turn_id) = start_streaming_turn(&mut app).await?;
    switch_model(
        &mut app,
        &turn_id,
        TurnModelSwitchSettings {
            thread_id,
            model_provider: Some("work".into()),
            model: Some(MODEL_A.into()),
            ..Default::default()
        },
    )
    .await?;
    expect_completion(&mut app, &turn_id).await?;
    let request = requests.single_request();
    assert_eq!(
        request.header("authorization").as_deref(),
        Some("Bearer work-fixture")
    );
    assert_eq!(request.body_json()["model"], MODEL_A);
    let messages = request.message_input_texts("user");
    assert_eq!(messages.last().map(String::as_str), Some("continue"));
    assert_eq!(original.requests().await.len(), 1);
    drop(release);
    original.shutdown().await;
    Ok(())
}

#[test_case(Some(MODEL_B), None, None; "model")]
#[test_case(None, Some(ReasoningEffort::High), None; "effort")]
#[test_case(None, None, Some("priority"); "speed")]
#[tokio::test]
async fn ag_switch_restarts_streaming_with_one_changed_setting(
    model: Option<&str>,
    effort: Option<ReasoningEffort>,
    speed: Option<&str>,
) -> Result<()> {
    let (release, gate) = oneshot::channel();
    let (server, _) = start_streaming_sse_server(vec![
        partial_reply(gate),
        vec![StreamingSseChunk {
            gate: None,
            body: responses::sse_completed("second"),
        }],
    ])
    .await;
    let home = TempDir::new()?;
    mock_config(home.path(), server.uri())?.write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized_with_timeout(DEFAULT_TIMEOUT)
        .await?;
    let (thread_id, turn_id) = start_streaming_turn(&mut app).await?;
    switch_model(
        &mut app,
        &turn_id,
        TurnModelSwitchSettings {
            thread_id,
            model: model.map(str::to_owned),
            effort: effort.clone(),
            service_tier: speed.map(|tier| Some(tier.to_owned())),
            ..Default::default()
        },
    )
    .await?;
    expect_completion(&mut app, &turn_id).await?;
    let requests = server.requests().await;
    assert_eq!(requests.len(), 2);
    let continued: Value = serde_json::from_slice(&requests[1])?;
    assert_eq!(continued["model"], model.unwrap_or(MODEL_A));
    if let Some(effort) = effort {
        assert_eq!(continued["reasoning"]["effort"], json!(effort));
    }
    assert_eq!(continued["service_tier"], json!(speed));
    drop(release);
    server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn ag_rejected_and_unchanged_selections_preserve_the_active_reply() -> Result<()> {
    let (release, gate) = oneshot::channel();
    let (server, _) = start_streaming_sse_server(vec![partial_reply(gate)]).await;
    let home = TempDir::new()?;
    mock_config(home.path(), server.uri())?.write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized_with_timeout(DEFAULT_TIMEOUT)
        .await?;
    let (thread_id, turn_id) = start_streaming_turn(&mut app).await?;
    expect_rejection(
        &mut app,
        &thread_id,
        "stale-turn",
        json!({"model": MODEL_B}),
    )
    .await?;
    for settings in [
        json!({}),
        json!({"model": "  "}),
        json!({"model": "absent-from-catalog"}),
        json!({"modelProvider": "work", "effort": "medium"}),
        json!({"serviceTier": "unavailable"}),
    ] {
        expect_rejection(&mut app, &thread_id, &turn_id, settings).await?;
    }
    switch_model(
        &mut app,
        &turn_id,
        TurnModelSwitchSettings {
            thread_id: thread_id.clone(),
            effort: Some(ReasoningEffort::Low),
            ..Default::default()
        },
    )
    .await?;
    release
        .send(())
        .expect("the initial stream should remain open");
    expect_completion(&mut app, &turn_id).await?;
    expect_rejection(&mut app, &thread_id, &turn_id, json!({"model": MODEL_B})).await?;
    assert_eq!(server.requests().await.len(), 1);
    server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn ag_interrupt_after_switch_back_stops_the_original_turn() -> Result<()> {
    let (first, gate_a) = oneshot::channel();
    let (second, gate_b) = oneshot::channel();
    let (third, gate_c) = oneshot::channel();
    let (server, _) = start_streaming_sse_server(vec![
        partial_reply(gate_a),
        partial_reply(gate_b),
        partial_reply(gate_c),
    ])
    .await;
    let home = TempDir::new()?;
    mock_config(home.path(), server.uri())?.write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized_with_timeout(DEFAULT_TIMEOUT)
        .await?;
    let (thread_id, turn_id) = start_streaming_turn(&mut app).await?;
    for (count, model) in [(2, MODEL_B), (3, MODEL_A)] {
        switch_model(
            &mut app,
            &turn_id,
            TurnModelSwitchSettings {
                thread_id: thread_id.clone(),
                model: Some(model.into()),
                ..Default::default()
            },
        )
        .await?;
        timeout(DEFAULT_TIMEOUT, server.wait_for_request_count(count)).await?;
    }
    app.interrupt_turn_and_wait_for_aborted(thread_id, turn_id, DEFAULT_TIMEOUT)
        .await?;
    let requests = server.requests().await;
    let models = requests
        .iter()
        .map(|body| serde_json::from_slice::<Value>(body).map(|request| request["model"].clone()))
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(models, vec![json!(MODEL_A), json!(MODEL_B), json!(MODEL_A)]);
    drop((first, second, third));
    server.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn ag_switch_model_keeps_the_running_tool_result_and_updates_future_turns() -> Result<()> {
    let server = responses::start_mock_server().await;
    let requests = responses::mount_sse_sequence(
        &server,
        vec![
            create_request_user_input_sse_response("pause")?,
            responses::sse_completed("after-switch"),
            responses::sse_completed("next-turn"),
        ],
    )
    .await;
    let home = TempDir::new()?;
    mock_config(home.path(), &server.uri())?.write(home.path())?;
    // Neon and Astra differ in the computer-use review they require.
    let path = home.path().join("step-models.json");
    let mut catalog: ModelsResponse = serde_json::from_slice(&std::fs::read(&path)?)?;
    for model in &mut catalog.models {
        model.guardian = None;
        model.node_repl_auto_review_required = model.slug == MODEL_B;
    }
    std::fs::write(path, serde_json::to_vec(&catalog)?)?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized_with_timeout(DEFAULT_TIMEOUT)
        .await?;
    let thread = app.start_thread(ThreadStartParams::default()).await?.thread;
    let turn_id = start_turn(&mut app, &thread.id).await?;
    let request = timeout(DEFAULT_TIMEOUT, app.read_stream_until_request_message()).await??;
    let ServerRequest::ToolRequestUserInput { request_id, .. } = request else {
        anyhow::bail!("expected a pending question, received {request:?}");
    };
    let steer: TurnSteerResponse = app
        .request(|id| ClientRequest::TurnSteer {
            request_id: id,
            params: TurnSteerParams {
                thread_id: thread.id.clone(),
                expected_turn_id: turn_id.clone(),
                input: vec![UserInput::Text {
                    text: "Include the tool result.".into(),
                    text_elements: Vec::new(),
                }],
                client_user_message_id: None,
                responsesapi_client_metadata: None,
                responsesapi_client_metadata_patch: None,
                additional_context: None,
            },
        })
        .await?;
    assert_eq!(steer.turn_id, turn_id);
    for selection in [
        TurnModelSwitchSettings {
            thread_id: thread.id.clone(),
            model: Some(MODEL_B.into()),
            ..Default::default()
        },
        TurnModelSwitchSettings {
            thread_id: thread.id.clone(),
            effort: Some(ReasoningEffort::High),
            ..Default::default()
        },
        TurnModelSwitchSettings {
            thread_id: thread.id.clone(),
            service_tier: Some(Some("priority".into())),
            ..Default::default()
        },
    ] {
        switch_model(&mut app, &turn_id, selection).await?;
    }
    app.send_response(
        request_id,
        json!({"answers":{"confirm_path":{"answers":["Yes (Recommended)"]}}}),
    )
    .await?;
    expect_completion(&mut app, &turn_id).await?;
    let next_id = start_turn(&mut app, &thread.id).await?;
    expect_completion(&mut app, &next_id).await?;
    let requests = requests.requests();
    let [initial, continued, next] = requests.as_slice() else {
        anyhow::bail!("expected three requests, got {}", requests.len());
    };
    assert_eq!(initial.body_json()["model"], MODEL_A);
    let before = responses::canonical_turn_metadata(&initial.body_json())?;
    assert_eq!(before["node_repl_auto_review_required"], false);
    let messages = continued.message_input_texts("user");
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.as_str() == "Include the tool result.")
            .count(),
        1
    );
    let outputs = continued.inputs_of_type("function_call_output");
    assert_eq!(outputs.len(), 1);
    assert_eq!(outputs[0]["call_id"], "pause");
    assert!(
        outputs[0]["output"]
            .to_string()
            .contains("Yes (Recommended)")
    );
    for request in [continued, next] {
        let body = request.body_json();
        assert_eq!(body["model"], MODEL_B);
        let after = responses::canonical_turn_metadata(&body)?;
        assert_eq!(after["node_repl_auto_review_required"], true);
        assert_eq!(body["reasoning"]["effort"], "high");
        assert_eq!(body["service_tier"], "priority");
    }
    Ok(())
}
