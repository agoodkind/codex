use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Result;
use app_test_support::MockResponsesConfig;
use app_test_support::TestAppServer;
use app_test_support::create_final_assistant_message_sse_response;
use axum::Router;
use axum::body::Bytes;
use axum::http::header::CONTENT_TYPE;
use axum::response::IntoResponse;
use axum::routing::post;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::AskForApproval;
use codex_app_server_protocol::ListMcpServerStatusParams;
use codex_app_server_protocol::ListMcpServerStatusResponse;
use codex_app_server_protocol::McpServerConnectionStatus;
use codex_app_server_protocol::McpServerElicitationAction;
use codex_app_server_protocol::McpServerElicitationRequestResponse;
use codex_app_server_protocol::McpServerStatusDetail;
use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::ThreadQueueListParams;
use codex_app_server_protocol::ThreadQueueListResponse;
use codex_app_server_protocol::ThreadStartParams;
use codex_app_server_protocol::ThreadStartResponse;
use codex_app_server_protocol::TurnStartParams;
use codex_app_server_protocol::TurnStartResponse;
use codex_app_server_protocol::UserInput as V2UserInput;
use core_test_support::responses;
use pretty_assertions::assert_eq;
use serde_json::json;
use tempfile::TempDir;
use tokio::sync::Notify;
use tokio::time::timeout;

const TEST_TIMEOUT: Duration = Duration::from_secs(20);

async fn start_turn(app: &mut TestAppServer, params: TurnStartParams) -> Result<TurnStartResponse> {
    app.request(|request_id| ClientRequest::TurnStart { request_id, params })
        .await
}

fn sse_function_call(call_id: &str, name: &str, arguments: &serde_json::Value) -> String {
    responses::sse(vec![
        responses::ev_response_created("resp-call"),
        responses::ev_function_call_with_namespace(
            call_id,
            "mcp__codex_threads",
            name,
            &arguments.to_string(),
        ),
        responses::ev_completed("resp-call"),
    ])
}

async fn start_async_responses_server<F, Fut>(
    handler: F,
) -> Result<(String, tokio::task::JoinHandle<()>)>
where
    F: Fn(String) -> Fut + Clone + Send + Sync + 'static,
    Fut: std::future::Future<Output = String> + Send + 'static,
{
    let app = Router::new().route(
        "/v1/responses",
        post(move |body: Bytes| {
            let handler = handler.clone();
            async move {
                let text = String::from_utf8_lossy(&body).into_owned();
                let sse = handler(text).await;
                ([(CONTENT_TYPE, "text/event-stream")], sse).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((format!("http://{addr}"), task))
}

#[tokio::test]
async fn ag_daemon_exposes_codex_threads_without_terminal_mcp_and_runs_read_tools() -> Result<()> {
    let target_answer = "BUILD_STATUS_OK_42";
    let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
    let target_id_slot = Arc::new(Mutex::new(Option::<String>::None));
    let done_target = create_final_assistant_message_sse_response(target_answer)?;
    let done_source = create_final_assistant_message_sse_response("Read succeeded")?;
    let recorded_for_srv = Arc::clone(&recorded);
    let target_id_for_srv = Arc::clone(&target_id_slot);
    let (server_uri, _server_task) = start_async_responses_server(move |body| {
        let recorded = Arc::clone(&recorded_for_srv);
        let target_id_slot = Arc::clone(&target_id_for_srv);
        let done_target = done_target.clone();
        let done_source = done_source.clone();
        async move {
            recorded.lock().unwrap().push(body.clone());
            if body.contains("report build status") {
                return done_target;
            }
            if body.contains("read the other chat") && !body.contains(target_answer) {
                let target_id = target_id_slot.lock().unwrap().clone().expect("target id");
                return sse_function_call(
                    "call-read-1",
                    "read_thread",
                    &json!({"threadId": target_id}),
                );
            }
            done_source
        }
    })
    .await?;

    let codex_home = TempDir::new()?;
    MockResponsesConfig::new(&server_uri).write(codex_home.path())?;

    let mut app = TestAppServer::builder()
        .with_codex_home(codex_home.path())
        .build_initialized()
        .await?;

    let source = app.start_thread(ThreadStartParams::default()).await?.thread;
    let target = app.start_thread(ThreadStartParams::default()).await?.thread;
    *target_id_slot.lock().unwrap() = Some(target.id.clone());

    // Bulk listing omits internal `codex_threads`.
    let bulk: ListMcpServerStatusResponse = app
        .request(|request_id| ClientRequest::McpServerStatusList {
            request_id,
            params: ListMcpServerStatusParams {
                connector_id: None,
                environment_id: None,
                thread_id: Some(source.id.clone()),
                server_name: None,
                detail: Some(McpServerStatusDetail::ToolsAndAuthOnly),
                cursor: None,
                limit: None,
            },
        })
        .await?;
    assert!(
        bulk.data.iter().all(|row| row.name != "codex_threads"),
        "bulk mcpServerStatus/list must not expose internal codex_threads"
    );

    // Named probe works globally (threadId: None) and per-thread, exposing all 9 tools.
    for thread_id in [None, Some(source.id.clone())] {
        let status: ListMcpServerStatusResponse = app
            .request(|request_id| ClientRequest::McpServerStatusList {
                request_id,
                params: ListMcpServerStatusParams {
                    connector_id: None,
                    environment_id: None,
                    thread_id: thread_id.clone(),
                    server_name: Some("codex_threads".to_string()),
                    detail: Some(McpServerStatusDetail::ToolsAndAuthOnly),
                    cursor: None,
                    limit: None,
                },
            })
            .await?;
        let [row] = status.data.as_slice() else {
            anyhow::bail!("expected codex_threads entry for thread_id={thread_id:?}");
        };
        assert_eq!(row.name, "codex_threads");
        if thread_id.is_some() {
            assert_eq!(row.runtime_status, Some(McpServerConnectionStatus::Connected));
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            assert_eq!(row.tools.len(), 11);
            assert!(row.tools.contains_key("list_claude_sessions"));
            assert!(row.tools.contains_key("send_message_to_claude"));
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        assert_eq!(row.tools.len(), 9);
        for expected_tool in [
            "list_threads",
            "list_archived_threads",
            "read_thread",
            "wait_threads",
            "send_message_to_thread",
            "create_thread",
            "fork_thread",
            "set_thread_title",
            "set_thread_archived",
        ] {
            assert!(row.tools.contains_key(expected_tool), "missing {expected_tool}");
        }
        let send_props = row.tools["send_message_to_thread"]
            .input_schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .expect("send_message_to_thread properties");
        assert!(send_props.contains_key("queueWhenBusy"));
    }

    // Isolated dynamic-tools threads must not receive `codex_threads`.
    let isolated = app
        .request::<ThreadStartResponse>(|request_id| ClientRequest::ThreadStart {
            request_id,
            params: ThreadStartParams {
                isolated_dynamic_tools: true,
                ephemeral: Some(true),
                environments: Some(Vec::new()),
                base_instructions: Some("base".to_string()),
                developer_instructions: Some("dev".to_string()),
                ..Default::default()
            },
        })
        .await?
        .thread;
    let isolated_status: ListMcpServerStatusResponse = app
        .request(|request_id| ClientRequest::McpServerStatusList {
            request_id,
            params: ListMcpServerStatusParams {
                connector_id: None,
                environment_id: None,
                thread_id: Some(isolated.id),
                server_name: Some("codex_threads".to_string()),
                detail: Some(McpServerStatusDetail::ToolsAndAuthOnly),
                cursor: None,
                limit: None,
            },
        })
        .await?;
    assert!(isolated_status.data.is_empty());

    start_turn(&mut app, TurnStartParams {
        thread_id: target.id.clone(),
        input: vec![V2UserInput::Text {
            text: "report build status".to_string(),
            text_elements: Vec::new(),
        }],
        ..Default::default()
    })
    .await?;
    timeout(
        TEST_TIMEOUT,
        app.read_stream_until_notification_message("turn/completed"),
    )
    .await??;

    start_turn(&mut app, TurnStartParams {
        thread_id: source.id.clone(),
        input: vec![V2UserInput::Text {
            text: "read the other chat".to_string(),
            text_elements: Vec::new(),
        }],
        ..Default::default()
    })
    .await?;
    timeout(
        TEST_TIMEOUT,
        app.read_stream_until_notification_message("turn/completed"),
    )
    .await??;

    let recorded_requests = recorded.lock().unwrap();
    assert!(
        recorded_requests
            .iter()
            .any(|body| body.contains("read the other chat") && body.contains(target_answer)),
        "second model request should contain read_thread output with target message"
    );
    Ok(())
}

#[tokio::test]
async fn ag_send_message_to_thread_prompts_for_approval_and_queues_when_busy() -> Result<()> {
    let target_started = Arc::new(Notify::new());
    let release_target = Arc::new(Notify::new());
    let delegated_received = Arc::new(Notify::new());
    let target_id_slot = Arc::new(Mutex::new(Option::<String>::None));
    let source_calls = Arc::new(AtomicUsize::new(0));
    let done_sse = create_final_assistant_message_sse_response("done")?;

    let target_started_srv = Arc::clone(&target_started);
    let release_target_srv = Arc::clone(&release_target);
    let delegated_received_srv = Arc::clone(&delegated_received);
    let target_id_srv = Arc::clone(&target_id_slot);
    let source_calls_srv = Arc::clone(&source_calls);
    let (server_uri, _server_task) = start_async_responses_server(move |body| {
        let target_started = Arc::clone(&target_started_srv);
        let release_target = Arc::clone(&release_target_srv);
        let delegated_received = Arc::clone(&delegated_received_srv);
        let target_id_slot = Arc::clone(&target_id_srv);
        let source_calls = Arc::clone(&source_calls_srv);
        let done_sse = done_sse.clone();
        async move {
            if body.contains("hold target busy") && !body.contains("follow up once idle") {
                target_started.notify_one();
                release_target.notified().await;
                return done_sse;
            }
            if body.contains("follow up once idle") && body.contains("<codex_delegation>") {
                delegated_received.notify_one();
                return done_sse;
            }
            if body.contains("send queued message")
                && source_calls.fetch_add(1, Ordering::SeqCst) == 0
            {
                let target_id = target_id_slot.lock().unwrap().clone().expect("target id");
                return sse_function_call(
                    "call-send-busy",
                    "send_message_to_thread",
                    &json!({
                        "threadId": target_id,
                        "prompt": "follow up once idle",
                        "queueWhenBusy": true
                    }),
                );
            }
            done_sse
        }
    })
    .await?;

    let codex_home = TempDir::new()?;
    MockResponsesConfig::new(&server_uri).write(codex_home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(codex_home.path())
        .build_initialized()
        .await?;
    let source = app
        .start_thread(ThreadStartParams {
            approval_policy: Some(AskForApproval::OnRequest),
            ..Default::default()
        })
        .await?
        .thread;
    let target = app.start_thread(ThreadStartParams::default()).await?.thread;
    *target_id_slot.lock().unwrap() = Some(target.id.clone());

    // Start a busy turn on target and wait until its model request is in flight.
    start_turn(&mut app, TurnStartParams {
        thread_id: target.id.clone(),
        input: vec![V2UserInput::Text {
            text: "hold target busy".to_string(),
            text_elements: Vec::new(),
        }],
        ..Default::default()
    })
    .await?;
    timeout(TEST_TIMEOUT, target_started.notified()).await?;

    // Ask source to send a message with queueWhenBusy: true.
    start_turn(&mut app, TurnStartParams {
        thread_id: source.id.clone(),
        input: vec![V2UserInput::Text {
            text: "send queued message".to_string(),
            text_elements: Vec::new(),
        }],
        ..Default::default()
    })
    .await?;

    // Source must pause for user approval via McpServerElicitationRequest on codex_threads.
    let server_request = timeout(
        TEST_TIMEOUT,
        app.read_stream_until_request_message(),
    )
    .await??;
    let ServerRequest::McpServerElicitationRequest {
        request_id,
        params,
    } = server_request
    else {
        anyhow::bail!("expected McpServerElicitationRequest, got {server_request:?}");
    };
    assert_eq!(params.server_name, "codex_threads");
    assert_eq!(params.thread_id, source.id);

    // Approve the tool call.
    app.send_response(
        request_id,
        serde_json::to_value(McpServerElicitationRequestResponse {
            action: McpServerElicitationAction::Accept,
            content: None,
            meta: None,
        })?,
    )
    .await?;

    // Source turn finishes while target is still busy, with the message queued on target.
    timeout(
        TEST_TIMEOUT,
        app.read_stream_until_matching_notification("source turn completed", |notification| {
            notification.method == "turn/completed"
                && notification
                    .params
                    .as_ref()
                    .and_then(|params| params.get("threadId"))
                    .and_then(serde_json::Value::as_str)
                    == Some(source.id.as_str())
        }),
    )
    .await??;

    // Target's turn queue contains the delegated prompt and can be listed via thread/queue/list.
    let queue: ThreadQueueListResponse = app
        .request(|request_id| ClientRequest::ThreadQueueList {
            request_id,
            params: ThreadQueueListParams {
                thread_id: target.id.clone(),
                cursor: None,
                limit: None,
            },
        })
        .await?;
    assert_eq!(queue.data.len(), 1);

    // Release target's first turn and confirm the queued delegation starts automatically as the next turn.
    release_target.notify_one();
    timeout(TEST_TIMEOUT, delegated_received.notified()).await?;
    Ok(())
}

#[tokio::test]
async fn ag_daemon_chat_tools_create_fork_rename_archive_list_and_wait() -> Result<()> {
    let step = Arc::new(AtomicUsize::new(0));
    let target_id_slot = Arc::new(Mutex::new(Option::<String>::None));
    let created_id_slot = Arc::new(Mutex::new(Option::<String>::None));
    let done_sse = create_final_assistant_message_sse_response("done")?;

    let step_srv = Arc::clone(&step);
    let target_id_srv = Arc::clone(&target_id_slot);
    let created_id_srv = Arc::clone(&created_id_slot);
    let (server_uri, _server_task) = start_async_responses_server(move |body| {
        let step = Arc::clone(&step_srv);
        let target_id_slot = Arc::clone(&target_id_srv);
        let created_id_slot = Arc::clone(&created_id_srv);
        let done_sse = done_sse.clone();
        async move {
            if body.contains("child initial prompt") && body.contains("<codex_delegation>") {
                return done_sse;
            }
            if body.contains("exercise all daemon tools") {
                let current = step.fetch_add(1, Ordering::SeqCst);
                let target_id = target_id_slot.lock().unwrap().clone().expect("target id");
                match current {
                    0 => {
                        return sse_function_call(
                            "call-rename",
                            "set_thread_title",
                            &json!({"threadId": target_id, "title": "Renamed Target"}),
                        );
                    }
                    1 => {
                        return sse_function_call(
                            "call-list",
                            "list_threads",
                            &json!({"limit": 10}),
                        );
                    }
                    2 => {
                        return sse_function_call(
                            "call-create",
                            "create_thread",
                            &json!({
                                "prompt": "child initial prompt",
                                "title": "Child Task"
                            }),
                        );
                    }
                    3 => {
                        // Extract created threadId from previous function_call_output.
                        if let Some(idx) = body.find("\\\"threadId\\\":\\\"") {
                            let rest = &body[idx + "\\\"threadId\\\":\\\"".len()..];
                            if let Some(end) = rest.find("\\\"") {
                                *created_id_slot.lock().unwrap() = Some(rest[..end].to_string());
                            }
                        }
                        let wait_id = created_id_slot
                            .lock()
                            .unwrap()
                            .clone()
                            .unwrap_or(target_id);
                        return sse_function_call(
                            "call-wait",
                            "wait_threads",
                            &json!({
                                "targets": [{"threadId": wait_id}],
                                "timeoutMs": 5000
                            }),
                        );
                    }
                    4 => {
                        return sse_function_call(
                            "call-fork",
                            "fork_thread",
                            &json!({"threadId": target_id}),
                        );
                    }
                    5 => {
                        return sse_function_call(
                            "call-archive",
                            "set_thread_archived",
                            &json!({"threadId": target_id, "archived": true}),
                        );
                    }
                    6 => {
                        return sse_function_call(
                            "call-list-archived",
                            "list_archived_threads",
                            &json!({"limit": 10}),
                        );
                    }
                    _ => return done_sse,
                }
            }
            done_sse
        }
    })
    .await?;

    let codex_home = TempDir::new()?;
    MockResponsesConfig::new(&server_uri).write(codex_home.path())?;
    let mut app = TestAppServer::builder()
        .with_codex_home(codex_home.path())
        .build_initialized()
        .await?;

    let source = app
        .start_thread(ThreadStartParams {
            approval_policy: Some(AskForApproval::OnRequest),
            ..Default::default()
        })
        .await?
        .thread;
    let target = app.start_thread(ThreadStartParams::default()).await?.thread;
    *target_id_slot.lock().unwrap() = Some(target.id.clone());

    // Seed one completed turn on target so fork_thread has history.
    start_turn(
        &mut app,
        TurnStartParams {
            thread_id: target.id.clone(),
            input: vec![V2UserInput::Text {
                text: "seed target".to_string(),
                text_elements: Vec::new(),
            }],
            ..Default::default()
        },
    )
    .await?;
    timeout(
        TEST_TIMEOUT,
        app.read_stream_until_notification_message("turn/completed"),
    )
    .await??;

    start_turn(
        &mut app,
        TurnStartParams {
            thread_id: source.id.clone(),
            input: vec![V2UserInput::Text {
                text: "exercise all daemon tools".to_string(),
                text_elements: Vec::new(),
            }],
            ..Default::default()
        },
    )
    .await?;

    // Expect exactly two approval prompts: create_thread and fork_thread.
    let mut approved_tools = Vec::new();
    loop {
        let message = timeout(TEST_TIMEOUT, app.read_next_message()).await??;
        match message {
            codex_app_server_protocol::JSONRPCMessage::Request(request) => {
                let server_req = ServerRequest::try_from(request)?;
                let ServerRequest::McpServerElicitationRequest { request_id, params } = server_req
                else {
                    anyhow::bail!("unexpected server request: {server_req:?}");
                };
                assert_eq!(params.server_name, "codex_threads");
                if let codex_app_server_protocol::McpServerElicitationRequest::Form {
                    meta: Some(meta),
                    ..
                } = &params.request
                    && let Some(tool) = meta.get("tool_name").and_then(serde_json::Value::as_str)
                {
                    approved_tools.push(tool.to_string());
                }
                app.send_response(
                    request_id,
                    serde_json::to_value(McpServerElicitationRequestResponse {
                        action: McpServerElicitationAction::Accept,
                        content: None,
                        meta: None,
                    })?,
                )
                .await?;
            }
            codex_app_server_protocol::JSONRPCMessage::Notification(notification)
                if notification.method == "turn/completed"
                    && notification
                        .params
                        .as_ref()
                        .and_then(|params| params.get("threadId"))
                        .and_then(serde_json::Value::as_str)
                        == Some(source.id.as_str()) =>
            {
                break;
            }
            _ => {}
        }
    }

    assert_eq!(approved_tools, vec!["create_thread", "fork_thread"]);
    assert!(created_id_slot.lock().unwrap().is_some());
    assert_eq!(step.load(Ordering::SeqCst), 8);
    Ok(())
}
