//! [ag] Verify reactions against the model request and the history that clients read.

use anyhow::Result;
use app_test_support::MockResponsesConfig;
use app_test_support::TestAppServer;
use app_test_support::create_final_assistant_message_sse_response;
use codex_app_server_protocol::ThreadReadParams;
use codex_app_server_protocol::ThreadReadResponse;
use codex_app_server_protocol::ThreadStartParams;
use codex_app_server_protocol::ThreadStartResponse;
use codex_app_server_protocol::TurnCompletedNotification;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use codex_app_server_protocol::TurnStatus;
use codex_app_server_protocol::TurnSteerParams;
use codex_app_server_protocol::TurnSteerResponse;
use codex_app_server_protocol::UserInput;
use codex_protocol::reaction::METADATA_KEY;
use codex_protocol::reaction::NAMESPACE;
use codex_protocol::reaction::TOOL_NAME;
use core_test_support::responses;
use serde_json::json;
use std::collections::HashMap;
use tempfile::TempDir;

fn reaction_response(id: &str, emoji: &str) -> String {
    responses::sse(vec![
        responses::ev_response_created(id),
        responses::ev_function_call_with_namespace(
            id,
            NAMESPACE,
            TOOL_NAME,
            &json!({"emoji":emoji}).to_string(),
        ),
        responses::ev_completed(id),
    ])
}

#[tokio::test]
async fn ag_agent_reactions_end_the_turn_and_require_per_message_opt_in() -> Result<()> {
    let server = responses::start_mock_server().await;
    let model = responses::mount_sse_sequence(
        &server,
        vec![
            reaction_response("first", "👍🏽"),
            create_final_assistant_message_sse_response("👍🏽")?,
            reaction_response("invalid", "👍👍"),
            create_final_assistant_message_sse_response("Okay")?,
        ],
    )
    .await;
    let home = TempDir::new()?;
    MockResponsesConfig::new(&server.uri()).write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized()
        .await?;
    let ThreadStartResponse { thread, .. } = app.start_thread(ThreadStartParams::default()).await?;
    for (id, enabled, count) in [("a", true, 1), ("b", false, 2), ("c", true, 4)] {
        let request = app
            .send_turn_start_request(TurnStartParams {
                thread_id: thread.id.clone(),
                client_user_message_id: Some(id.into()),
                input: vec![UserInput::Text {
                    text: "Thanks".into(),
                    text_elements: Vec::new(),
                }],
                responsesapi_client_metadata_patch: enabled
                    .then(|| HashMap::from([(METADATA_KEY.into(), "true".into())])),
                ..Default::default()
            })
            .await?;
        let _: TurnStartResponse = app.read_response(request).await?;
        let completed: TurnCompletedNotification = app.read_notification("turn/completed").await?;
        assert_eq!(completed.turn.status, TurnStatus::Completed);
        let requests = model.requests();
        assert_eq!(requests.len(), count);
        let body = requests[count - 1].body_json();
        assert_eq!(body["tools"].to_string().contains(TOOL_NAME), enabled);
        assert!(!body["client_metadata"].to_string().contains(METADATA_KEY));
    }
    let request = app
        .send_thread_read_request(ThreadReadParams {
            thread_id: thread.id,
            include_turns: true,
        })
        .await?;
    let read: ThreadReadResponse = app.read_response(request).await?;
    let turns = read.thread.turns;
    assert_eq!(turns.len(), 3);
    let items = serde_json::to_value(&turns[0].items)?;
    let items = items.as_array().unwrap();
    assert!(!items.iter().any(|item| item["type"] == "agentMessage"));
    let reactions: Vec<_> = items
        .iter()
        .filter(|item| item["name"] == TOOL_NAME)
        .collect();
    assert_eq!(reactions.len(), 1);
    let value: serde_json::Value = serde_json::from_str(reactions[0]["output"].as_str().unwrap())?;
    assert_eq!(value, json!({"clientId": "a", "emoji": "👍🏽"}));
    for (turn, expected) in turns[1..].iter().zip(["👍🏽", "Okay"]) {
        let items = serde_json::to_value(&turn.items)?;
        let items = items.as_array().unwrap();
        assert!(!items.iter().any(|item| item["name"] == TOOL_NAME));
        assert!(
            items
                .iter()
                .any(|item| item["type"] == "agentMessage" && item["text"] == expected)
        );
    }
    Ok(())
}

#[tokio::test]
async fn ag_steer_invalidates_a_reaction_before_the_next_model_request() -> Result<()> {
    let stale = responses::ev_function_call_with_namespace(
        "stale",
        NAMESPACE,
        TOOL_NAME,
        &json!({"emoji":"👎"}).to_string(),
    );
    let server = responses::start_websocket_server(vec![vec![
        vec![responses::ev_completed("warmup")],
        vec![stale.clone(), responses::ev_completed("first")],
        vec![
            responses::ev_function_call_with_namespace(
                "current",
                NAMESPACE,
                TOOL_NAME,
                &json!({"emoji":"👍"}).to_string(),
            ),
            responses::ev_completed("second"),
        ],
    ]])
    .await;
    let release = server.gate_response_event(&stale);
    let home = TempDir::new()?;
    MockResponsesConfig::new(&server.uri().replacen("ws://", "http://", 1))
        .with_provider_config("supports_websockets = true")
        .write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized()
        .await?;
    let ThreadStartResponse { thread, .. } = app.start_thread(ThreadStartParams::default()).await?;
    server.wait_for_warmup(0).await?;
    let preference = HashMap::from([(METADATA_KEY.into(), "true".into())]);
    let input = vec![UserInput::Text {
        text: "Thanks".into(),
        text_elements: Vec::new(),
    }];
    let request = app
        .send_turn_start_request(TurnStartParams {
            thread_id: thread.id.clone(),
            client_user_message_id: Some("first".into()),
            input: input.clone(),
            responsesapi_client_metadata_patch: Some(preference.clone()),
            ..Default::default()
        })
        .await?;
    let started: TurnStartResponse = app.read_response(request).await?;
    server.wait_for_generation(0, 0).await?;
    let request = app
        .send_turn_steer_request(TurnSteerParams {
            thread_id: thread.id.clone(),
            expected_turn_id: started.turn.id,
            client_user_message_id: Some("second".into()),
            input,
            responsesapi_client_metadata: None,
            responsesapi_client_metadata_patch: Some(preference),
            additional_context: None,
        })
        .await?;
    let _: TurnSteerResponse = app.read_response(request).await?;
    release.send(()).expect("release the first model response");
    let completed: TurnCompletedNotification = app.read_notification("turn/completed").await?;
    assert_eq!(completed.turn.status, TurnStatus::Completed);
    let request = app
        .send_thread_read_request(ThreadReadParams {
            thread_id: thread.id,
            include_turns: true,
        })
        .await?;
    let read: ThreadReadResponse = app.read_response(request).await?;
    let items = serde_json::to_value(&read.thread.turns[0].items)?;
    let reactions: Vec<_> = items
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["name"] == TOOL_NAME)
        .collect();
    assert_eq!(reactions.len(), 1);
    let value: serde_json::Value = serde_json::from_str(reactions[0]["output"].as_str().unwrap())?;
    assert_eq!(value, json!({"clientId": "second", "emoji": "👍"}));
    Ok(())
}
