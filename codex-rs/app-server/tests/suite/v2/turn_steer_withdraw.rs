//! [ag] Take back steers that the model has not read.

use anyhow::Result;
use app_test_support::MockResponsesConfig;
use app_test_support::TestAppServer;
use app_test_support::create_request_user_input_sse_response;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::ThreadStartParams;
use codex_app_server_protocol::ThreadStartResponse;
use codex_app_server_protocol::TurnCompletedNotification;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use codex_app_server_protocol::TurnStatus;
use codex_app_server_protocol::TurnSteerParams;
use codex_app_server_protocol::TurnSteerResponse;
use codex_app_server_protocol::TurnSteerWithdrawParams;
use codex_app_server_protocol::TurnSteerWithdrawResponse;
use codex_app_server_protocol::UserInput;
use codex_features::Feature;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use serde_json::json;
use std::time::Duration;
use tempfile::TempDir;
use tokio::time::timeout;

const TIMEOUT: Duration = Duration::from_secs(10);

fn text(text: &str) -> Vec<UserInput> {
    vec![UserInput::Text {
        text: text.to_string(),
        text_elements: Vec::new(),
    }]
}

async fn withdraw(
    app: &mut TestAppServer,
    thread_id: &str,
    turn_id: &str,
    ids: &[&str],
) -> Result<Vec<String>> {
    let response: TurnSteerWithdrawResponse = app
        .request(|request_id| ClientRequest::TurnSteerWithdraw {
            request_id,
            params: TurnSteerWithdrawParams {
                thread_id: thread_id.to_string(),
                turn_id: turn_id.to_string(),
                client_user_message_ids: ids.iter().map(ToString::to_string).collect(),
            },
        })
        .await?;
    Ok(response.withdrawn)
}

#[tokio::test]
async fn ag_withdrawn_steer_never_reaches_the_model() -> Result<()> {
    let server = responses::start_mock_server().await;
    let requests = responses::mount_sse_sequence(
        &server,
        vec![
            create_request_user_input_sse_response("pause")?,
            responses::sse_completed("after-answer"),
        ],
    )
    .await;
    let home = TempDir::new()?;
    MockResponsesConfig::new(&server.uri())
        .with_provider_config("supports_websockets = false")
        .enable_feature(Feature::DefaultModeRequestUserInput)
        .write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .build_initialized_with_timeout(TIMEOUT)
        .await?;
    let start = app
        .send_thread_start_request_with_auto_env(ThreadStartParams::default())
        .await?;
    let ThreadStartResponse { thread, .. } = app.read_response(start).await?;
    let TurnStartResponse { turn } = app
        .request(|request_id| ClientRequest::TurnStart {
            request_id,
            params: TurnStartParams {
                thread_id: thread.id.clone(),
                input: text("begin"),
                ..Default::default()
            },
        })
        .await?;
    let request = timeout(TIMEOUT, app.read_stream_until_request_message()).await??;
    let ServerRequest::ToolRequestUserInput { request_id, .. } = request else {
        anyhow::bail!("expected a question, received {request:?}");
    };

    for id in ["keep", "drop"] {
        let steer: TurnSteerResponse = app
            .request(|request_id| ClientRequest::TurnSteer {
                request_id,
                params: TurnSteerParams {
                    thread_id: thread.id.clone(),
                    client_user_message_id: Some(id.to_string()),
                    input: text(&format!("steer to {id}")),
                    responsesapi_client_metadata: None,
                    responsesapi_client_metadata_patch: None,
                    additional_context: None,
                    expected_turn_id: turn.id.clone(),
                },
            })
            .await?;
        assert_eq!(steer.turn_id, turn.id);
    }
    assert_eq!(
        withdraw(&mut app, &thread.id, "another-turn", &["drop"]).await?,
        Vec::<String>::new()
    );
    assert_eq!(
        withdraw(&mut app, &thread.id, &turn.id, &["drop", "unknown"]).await?,
        vec!["drop".to_string()]
    );

    app.send_response(
        request_id,
        json!({"answers":{"confirm_path":{"answers":["Yes (Recommended)"]}}}),
    )
    .await?;
    let completed: TurnCompletedNotification =
        timeout(TIMEOUT, app.read_notification("turn/completed")).await??;
    assert_eq!(completed.turn.status, TurnStatus::Completed);
    // The model has already read this steer.
    assert_eq!(
        withdraw(&mut app, &thread.id, &turn.id, &["keep"]).await?,
        Vec::<String>::new()
    );

    let steers: Vec<_> = requests
        .requests()
        .iter()
        .flat_map(|request| request.message_input_texts("user"))
        .filter(|text| text.starts_with("steer to"))
        .collect();
    assert_eq!(steers, vec!["steer to keep".to_string()]);
    Ok(())
}
