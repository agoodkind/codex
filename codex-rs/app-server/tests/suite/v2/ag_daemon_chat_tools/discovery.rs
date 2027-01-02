use anyhow::Result;
use app_test_support::MockResponsesConfig;
use app_test_support::TestAppServer;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::ThreadForkParams;
use codex_app_server_protocol::ThreadForkResponse;
use codex_app_server_protocol::ThreadResumeParams;
use codex_app_server_protocol::ThreadResumeResponse;
use codex_app_server_protocol::ThreadStartParams;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::UserInput;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use serde_json::json;
use tempfile::TempDir;

#[tokio::test]
async fn ag_thread_reads_are_direct_while_sending_stays_searchable() -> Result<()> {
    let server = responses::start_mock_server().await;
    let search = responses::sse(vec![
        responses::ev_tool_search_call("search", &json!({"query": "send_message_to_thread"})),
        responses::ev_completed("search-turn"),
    ]);
    let mock = responses::mount_sse_sequence(
        &server,
        vec![
            responses::sse_completed("start"),
            responses::sse_completed("fork"),
            search,
            responses::sse_completed("done"),
        ],
    )
    .await;
    let home = TempDir::new()?;
    MockResponsesConfig::new(&server.uri())
        .with_model("gpt-5.5")
        .with_extra_config("[features.code_mode]\nenabled = false")
        .write(home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .without_managed_config()
        .build_initialized()
        .await?;
    let thread = app.start_thread(ThreadStartParams::default()).await?.thread;
    let request = |thread_id| TurnStartParams {
        thread_id,
        input: vec![UserInput::Text {
            text: "Which tools can inspect another chat?".into(),
            text_elements: vec![],
        }],
        ..Default::default()
    };
    app.start_turn_and_wait_for_completion(request(thread.id.clone()))
        .await?;

    assert_direct_reads(&mock.requests()[0].body_json());
    let fork: ThreadForkResponse = app
        .request(|request_id| ClientRequest::ThreadFork {
            request_id,
            params: ThreadForkParams {
                thread_id: thread.id,
                ..Default::default()
            },
        })
        .await?;
    app.start_turn_and_wait_for_completion(request(fork.thread.id.clone()))
        .await?;
    assert_direct_reads(&mock.requests()[1].body_json());
    app.shutdown_gracefully().await?;

    let mut app = TestAppServer::builder()
        .with_codex_home(home.path())
        .without_managed_config()
        .build_initialized()
        .await?;
    let resumed: ThreadResumeResponse = app
        .request(|request_id| ClientRequest::ThreadResume {
            request_id,
            params: ThreadResumeParams {
                thread_id: fork.thread.id,
                ..Default::default()
            },
        })
        .await?;
    app.start_turn_and_wait_for_completion(request(resumed.thread.id))
        .await?;
    let requests = mock.requests();
    assert_direct_reads(&requests[2].body_json());
    let discovered = requests[3].tool_search_output("search");
    assert!(
        responses::namespace_child_tool(
            &discovered,
            "mcp__codex_threads",
            "send_message_to_thread"
        )
        .is_some()
    );
    Ok(())
}

fn assert_direct_reads(initial: &serde_json::Value) {
    let tools = initial["tools"].as_array().expect("initial tools");
    assert!(tools.iter().any(|tool| tool["type"] == "tool_search"));
    let namespace = "mcp__codex_threads";
    let chat = tools
        .iter()
        .find(|tool| tool["name"] == namespace)
        .expect("chat tools");
    let mut direct = chat["tools"]
        .as_array()
        .expect("chat functions")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect::<Vec<_>>();
    direct.sort_unstable();
    assert_eq!(direct, vec!["list_threads", "read_thread"]);
}
