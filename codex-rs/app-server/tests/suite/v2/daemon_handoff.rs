//! [ag] Exercise the public socket while the successor still owns a running turn.

use super::DEFAULT_READ_TIMEOUT;
use super::connect_default_daemon_client;
use super::create_config_toml;
use super::daemon_command;
use super::request;
use super::spawn_server;
use super::start_thread;
use super::start_turn;
use super::stream_chunk;
use super::wait_for_requests;
use super::wait_success;
use anyhow::Context;
use anyhow::Result;
use codex_app_server_transport::app_server_control_socket_path;
use codex_uds::UnixStream;
use core_test_support::streaming_sse::start_streaming_sse_server;
use futures::SinkExt;
use futures::StreamExt;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::path::Path;
use tempfile::TempDir;
use tokio::process::Child;
use tokio::process::Command;
use tokio::sync::oneshot;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::client_async;
use tokio_tungstenite::tungstenite::Message;

type Socket = WebSocketStream<UnixStream>;

async fn control(path: &Path, command: &str) -> Result<Socket> {
    let stream = UnixStream::connect(path).await?;
    let (mut socket, _) = client_async("ws://localhost/daemon/shutdown", stream).await?;
    socket
        .send(Message::Text(command.to_string().into()))
        .await?;
    Ok(socket)
}

async fn reply(socket: &mut Socket) -> Result<String> {
    let message = timeout(DEFAULT_READ_TIMEOUT, socket.next())
        .await?
        .context("daemon closed the connection")??;
    Ok(message.into_text()?.to_string())
}

async fn handoff(path: &Path, command: &str) -> Result<Socket> {
    let mut socket = control(path, command).await?;
    assert_eq!(reply(&mut socket).await?, "routing");
    assert_eq!(reply(&mut socket).await?, "ready");
    Ok(socket)
}

async fn start_successor(
    root: &Path,
    private: &Path,
    source: &Child,
) -> Result<(Child, Socket, String)> {
    launch_successor(daemon_command(root, private)?, private, source).await
}

async fn launch_successor(
    mut server: Command,
    private: &Path,
    source: &Child,
) -> Result<(Child, Socket, String)> {
    let successor = server.env("CODEX_HANDOFF_SUCCESSOR", "1").spawn()?;
    let observer = connect_default_daemon_client(private).await?;
    let version = reply(&mut control(private, "transfer:version").await?).await?;
    let command = format!("handoff:{}:{version}", source.id().context("source PID")?);
    Ok((successor, observer, command))
}

async fn promote(
    mut updater: Socket,
    source: &mut Child,
    successor: &Child,
    private: &Path,
) -> Result<()> {
    updater.send(Message::Text("restart".into())).await?;
    assert_eq!(reply(&mut updater).await?, "restarting");
    wait_success(source).await?;
    let promote = format!("promote:{}", successor.id().context("successor PID")?);
    assert_eq!(
        reply(&mut control(private, &promote).await?).await?,
        "promoted"
    );
    Ok(())
}

async fn completion(client: &mut Socket) -> Result<Value> {
    timeout(DEFAULT_READ_TIMEOUT, async {
        loop {
            let event: Value = serde_json::from_str(&reply(client).await?)?;
            if event["method"] == "turn/completed" {
                let turn = &event["params"]["turn"];
                assert_eq!(turn["status"], "completed");
                return Ok(turn["id"].clone());
            }
        }
    })
    .await?
}

// [ag] Released CLIs expose app-server as a subcommand and omit test-only flags.
fn handoff_command(variable: &str, root: &Path, socket: &Path) -> Result<Command> {
    let Some(binary) = std::env::var_os(variable) else {
        return daemon_command(root, socket);
    };
    let path = Path::new(&binary);
    anyhow::ensure!(
        path.is_absolute() && path.is_file(),
        "Set {variable} to an absolute path to a Codex executable: {}",
        path.display()
    );
    let mut command = Command::new(path);
    command
        .arg("app-server")
        .env("HOME", root)
        .env("CODEX_SQLITE_HOME", root);
    Ok(super::configure_daemon(command, root, socket))
}

async fn experimental_client(public: &Path) -> Result<Socket> {
    super::connect_daemon_client(
        public,
        codex_app_server_protocol::InitializeCapabilities {
            experimental_api: true,
            ..Default::default()
        },
    )
    .await
}

// [ag] Keep one provider sideband open until both daemon processes exit.
#[tokio::test]
async fn ag_live_voice_survives_two_daemon_exits() -> Result<()> {
    use app_test_support::{ChatGptAuthFixture, MockResponsesConfig, write_chatgpt_auth};
    use codex_config::types::AuthCredentialsStoreMode;
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("ws://{}", listener.local_addr()?);
    let (mock, _) = start_streaming_sse_server(vec![]).await;
    MockResponsesConfig::new(mock.uri())
        .with_root_config(&format!("experimental_realtime_ws_base_url = \"{endpoint}\"\ncli_auth_credentials_store = \"file\""))
        .with_extra_config("[realtime]\nversion = \"v3\"\ntype = \"conversational\"")
        .write(&root)?;
    write_chatgpt_auth(
        &root,
        ChatGptAuthFixture::new("voice-test")
            .account_id("local")
            .chatgpt_user_id("local"),
        AuthCredentialsStoreMode::File,
    )?;
    let public = app_server_control_socket_path(&root)?;
    let public = public.as_path();
    let capabilities = || codex_app_server_protocol::InitializeCapabilities {
        experimental_api: true,
        ..Default::default()
    };
    let mut source = spawn_server(&root, public)?;
    let mut client = super::connect_daemon_client(public, capabilities()).await?;
    let thread = start_thread(&mut client, 2, json!({"historyMode":"paginated"}))
        .await?
        .thread
        .id;
    let call = "rtc_handoff";
    request(
        &mut client,
        3,
        "thread/realtime/start",
        json!({
            "threadId":thread,"clientManagedHandoffs":true,
            "outputModality":"audio","includeStartupContext":false,
            "realtimeSessionId":call,"voiceSessionId":uuid::Uuid::new_v4(),
            "version":"v3","transport":{"type":"existingCall","callId":call}
        }),
    )
    .await?;
    let (stream, _) = timeout(DEFAULT_READ_TIMEOUT, listener.accept())
        .await
        .context("missing sideband handshake")??;
    let mut peer = tokio_tungstenite::accept_async(stream).await?;
    let mut starts = 0;
    for round in 0..=2 {
        let part = format!("part-{round}");
        let event = json!({"type":"input_transcript.added","item":{"text":part}});
        peer.send(Message::Text(event.to_string().into())).await?;
        timeout(DEFAULT_READ_TIMEOUT, async {
            loop {
                let event: Value = serde_json::from_str(&reply(&mut client).await?)?;
                match event["method"].as_str() {
                    Some("thread/realtime/started") => {
                        starts += 1;
                        assert_eq!(event["params"]["realtimeSessionId"], call);
                    }
                    Some("thread/realtime/transcript/delta") => {
                        assert_eq!(event["params"]["delta"], part);
                        break anyhow::Ok(());
                    }
                    Some("thread/realtime/closed" | "thread/realtime/error") => {
                        anyhow::bail!("The original call stopped during round {round}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .with_context(|| format!("missing caption in round {round}"))??;
        request(
            &mut client,
            4,
            "thread/realtime/appendSpeech",
            json!({"threadId":thread,"text":part}),
        )
        .await?;
        let outgoing = timeout(DEFAULT_READ_TIMEOUT, peer.next())
            .await?
            .context("sideband ended")??;
        assert!(outgoing.to_text()?.contains(&part));
        if round == 2 {
            break;
        }
        let private = public.with_file_name("successor.sock");
        let (successor, _observer, command) = start_successor(&root, &private, &source).await?;
        let updater = handoff(public, &command)
            .await
            .with_context(|| format!("voice transfer {round}"))?;
        promote(updater, &mut source, &successor, &private).await?;
        source = successor;
        client = super::connect_daemon_client(public, capabilities()).await?;
        request(&mut client, 2, "thread/resume", json!({"threadId":thread})).await?;
    }
    assert_eq!(starts, 1);
    let caption = "part-0part-1part-2";
    let done = json!({"type":"turn.done","turn":{"role":"user","transcript":caption}});
    peer.send(Message::Text(done.to_string().into())).await?;
    timeout(DEFAULT_READ_TIMEOUT, async {
        loop {
            let event: Value = serde_json::from_str(&reply(&mut client).await?)?;
            if event["method"] == "thread/realtime/transcript/done" {
                assert_eq!(event["params"]["text"], caption);
                return anyhow::Ok(());
            }
        }
    })
    .await??;
    let page = request(
        &mut client,
        6,
        "thread/timeline/list",
        json!({"threadId":thread}),
    )
    .await?;
    let captions = page["data"]
        .as_array()
        .context("voice timeline")?
        .iter()
        .filter(|entry| entry["item"]["type"] == "transcriptSegment")
        .map(|entry| entry["item"]["text"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(captions, [Some(caption)]);
    request(
        &mut client,
        5,
        "thread/realtime/stop",
        json!({"threadId":thread}),
    )
    .await?;
    let close = timeout(DEFAULT_READ_TIMEOUT, peer.next())
        .await?
        .context("missing sideband close")??;
    assert!(matches!(close, Message::Close(_)));
    assert!(futures::poll!(Box::pin(listener.accept())).is_pending());
    source.kill().await?;
    mock.shutdown().await;
    Ok(())
}

// [ag] Each promotion must finish before the next owner receives an answer.
#[tokio::test]
async fn ag_blocking_question_survives_two_daemon_exits() -> Result<()> {
    use core_test_support::responses;
    use core_test_support::streaming_sse::StreamingSseChunk;
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let question = json!({"questions":[{
        "id":"color", "header":"Color", "question":"Choose a color",
        "options":[{"label":"Blue","description":"Use blue."},{"label":"Green","description":"Use green."}]
    }]});
    let (mock, _events) = start_streaming_sse_server(vec![
        vec![StreamingSseChunk {
            gate: None,
            body: responses::sse(vec![
                responses::ev_response_created("question"),
                responses::ev_function_call("choice", "request_user_input", &question.to_string()),
                responses::ev_completed("question"),
            ]),
        }],
        vec![stream_chunk(None, "Blue")?],
    ])
    .await;
    create_config_toml(&root, mock.uri(), "never")?;
    let public = app_server_control_socket_path(&root)?;
    let public = public.as_path();
    let mut source = spawn_server(&root, public)?;
    let mut client = connect_default_daemon_client(public).await?;
    let thread = start_thread(
        &mut client,
        2,
        json!({"config":{
            "features.default_mode_request_user_input":true,
            "tools.experimental_request_user_input.blocking_only":true
        }}),
    )
    .await?
    .thread
    .id;
    start_turn(&mut client, 3, &thread).await?;
    let mut original = None;
    for round in 0..=2 {
        let current = timeout(DEFAULT_READ_TIMEOUT, async {
            loop {
                let message: Value = serde_json::from_str(&reply(&mut client).await?)?;
                if message["method"] == "item/tool/requestUserInput" {
                    return anyhow::Ok(message);
                }
            }
        })
        .await
        .with_context(|| format!("Owner {round} did not publish the pending question"))??;
        assert_eq!(current["params"]["itemId"], "choice");
        assert_eq!(current["params"]["isBlocking"], true);
        assert_eq!(&current, original.get_or_insert_with(|| current.clone()));
        assert_eq!(mock.requests().await.len(), 1);
        if round == 2 {
            let answer =
                json!({"id":current["id"],"result":{"answers":{"color":{"answers":["Blue"]}}}});
            client
                .send(Message::Text(answer.to_string().into()))
                .await?;
            assert_eq!(completion(&mut client).await?, current["params"]["turnId"]);
            break;
        }
        let private = public.with_file_name("successor.sock");
        let (successor, _observer, command) = start_successor(&root, &private, &source).await?;
        let updater = handoff(public, &command).await?;
        promote(updater, &mut source, &successor, &private).await?;
        source = successor;
        client = connect_default_daemon_client(public).await?;
        request(&mut client, 2, "thread/resume", json!({"threadId":thread})).await?;
    }
    let requests = mock.requests().await;
    assert_eq!(requests.len(), 2);
    let body: Value = serde_json::from_slice(&requests[1])?;
    let input = body["input"].as_array().context("model input")?;
    let outputs: Vec<_> = input
        .iter()
        .filter(|item| item["type"] == "function_call_output" && item["call_id"] == "choice")
        .collect();
    assert_eq!(outputs.len(), 1);
    assert!(outputs[0]["output"].to_string().contains("Blue"));
    source.kill().await?;
    Ok(())
}

#[cfg(unix)]
#[test_case::test_case("accept")]
#[test_case::test_case("decline")]
#[tokio::test]
async fn ag_command_review_survives_two_daemon_exits(decision: &str) -> Result<()> {
    use core_test_support::responses;
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    std::fs::write(
        root.join("approval-effect.sh"),
        include_str!("approval-effect.sh"),
    )?;
    let args = json!({
        "cmd":"bash approval-effect.sh",
        "login":false,
        "tty":false,
        "sandbox_permissions":"require_escalated",
        "justification":"Record one test launch outside the read-only workspace."
    });
    let body = responses::sse(vec![
        responses::ev_response_created("command"),
        responses::ev_function_call("launch", "exec_command", &args.to_string()),
        responses::ev_completed("command"),
    ]);
    let output = review_after_two_updates(
        &root,
        body,
        "item/commandExecution/requestApproval",
        "launch",
        json!({"decision":decision}),
    )
    .await?;
    if decision == "accept" {
        assert!(output.contains("Process exited with code 0"), "{output}");
        assert_eq!(
            std::fs::read_to_string(root.join("effect"))?
                .lines()
                .count(),
            1
        );
    } else {
        assert!(output.contains("rejected by user"), "{output}");
        assert!(!root.join("effect").exists());
    }
    Ok(())
}

#[tokio::test]
async fn ag_permission_approval_survives_two_daemon_exits() -> Result<()> {
    use core_test_support::responses;
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let args = json!({"permissions":{"file_system":{"write":["allowed"]}}});
    let body = responses::sse(vec![
        responses::ev_response_created("permission"),
        responses::ev_function_call("permit", "request_permissions", &args.to_string()),
        responses::ev_completed("permission"),
    ]);
    let answer = json!({"permissions":{"fileSystem":{"write":[root.join("allowed"),root.join("unrequested")]}},"scope":"turn"});
    let output = review_after_two_updates(
        &root,
        body,
        "item/permissions/requestApproval",
        "permit",
        answer,
    )
    .await?;
    assert!(output.contains("allowed"));
    assert!(!output.contains("unrequested"));
    Ok(())
}

async fn review_after_two_updates(
    root: &Path,
    body: String,
    method: &str,
    call: &str,
    answer: Value,
) -> Result<String> {
    use core_test_support::streaming_sse::StreamingSseChunk;
    let (mock, _events) = start_streaming_sse_server(vec![
        vec![StreamingSseChunk { gate: None, body }],
        vec![stream_chunk(None, "Completed")?],
    ])
    .await;
    create_config_toml(root, mock.uri(), "on-request")?;
    let public = app_server_control_socket_path(root)?;
    let public = public.as_path();
    let mut source = spawn_server(root, public)?;
    let mut client = connect_default_daemon_client(public).await?;
    let thread = start_thread(&mut client,2,json!({"config":{"features.request_permissions_tool":true,"features.unified_exec":true,"features.shell_snapshot":false}})).await?.thread.id;
    start_turn(&mut client, 3, &thread).await?;
    let mut original = None;
    for round in 0..=2 {
        let current = timeout(DEFAULT_READ_TIMEOUT, async {
            loop {
                let message: Value = serde_json::from_str(&reply(&mut client).await?)?;
                if message["method"] == method {
                    return anyhow::Ok(message);
                }
                anyhow::ensure!(
                    message["method"] != "turn/completed",
                    "Turn completed before approval"
                );
            }
        })
        .await
        .with_context(|| format!("Owner {round} did not publish the approval"))??;
        assert_eq!(current["params"]["itemId"], call);
        assert_eq!(&current, original.get_or_insert_with(|| current.clone()));
        assert_eq!(mock.requests().await.len(), 1);
        assert!(!root.join("effect").exists());
        if round == 2 {
            let response = json!({"id":current["id"],"result":answer});
            client
                .send(Message::Text(response.to_string().into()))
                .await?;
            assert_eq!(completion(&mut client).await?, current["params"]["turnId"]);
            break;
        }
        let private = public.with_file_name("successor.sock");
        let (successor, _observer, command) = start_successor(root, &private, &source).await?;
        let updater = handoff(public, &command)
            .await
            .with_context(|| format!("Transfer {round}"))?;
        promote(updater, &mut source, &successor, &private).await?;
        source = successor;
        client = connect_default_daemon_client(public).await?;
        request(&mut client, 2, "thread/resume", json!({"threadId":thread})).await?;
    }
    let requests = mock.requests().await;
    assert_eq!(requests.len(), 2);
    let body: Value = serde_json::from_slice(&requests[1])?;
    let outputs: Vec<_> = body["input"]
        .as_array()
        .context("model input")?
        .iter()
        .filter(|item| item["type"] == "function_call_output" && item["call_id"] == call)
        .collect();
    assert_eq!(outputs.len(), 1);
    source.kill().await?;
    Ok(outputs[0]["output"].to_string())
}

// [ag] A side chat must open and accept input before the parent finishes.
#[test_case::test_case(false, true; "temporary side chat")]
#[test_case::test_case(true, false; "saved side chat")]
#[test_case::test_case(false, false; "regular fork")]
#[tokio::test]
async fn ag_fork_works_during_a_running_parent_handoff(
    attached: bool,
    ephemeral: bool,
) -> Result<()> {
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let (finish, gate) = oneshot::channel();
    let (mock, _completions) = start_streaming_sse_server(vec![
        vec![stream_chunk(None, "History from the parent")?],
        vec![stream_chunk(Some(gate), "Pending parent reply")?],
        vec![stream_chunk(None, "Reply from the fork")?],
    ])
    .await;
    create_config_toml(&root, mock.uri(), "never")?;
    let public = app_server_control_socket_path(&root)?;
    let public = public.as_path();
    let private = public.with_file_name("successor.sock");
    let mut original = handoff_command("CODEX_TEST_HANDOFF_SOURCE_CLI", &root, public)?;
    let replacement = handoff_command("CODEX_TEST_HANDOFF_SUCCESSOR_CLI", &root, &private)?;
    let mut source = original.spawn()?;
    let mut client = experimental_client(public).await?;
    let parent = start_thread(&mut client, 2, json!({"historyMode":"paginated"}))
        .await?
        .thread
        .id;
    start_turn(&mut client, 3, &parent).await?;
    completion(&mut client).await?;
    let pending = request(
        &mut client,
        4,
        "turn/start",
        json!({
            "threadId":parent,"input":[{"type":"text","text":"Keep working"}]
        }),
    )
    .await?;
    wait_for_requests(&mock, 2).await?;
    let (mut successor, mut observer, command) =
        launch_successor(replacement, &private, &source).await?;
    let mut updater = control(public, &command).await?;
    assert_eq!(reply(&mut updater).await?, "routing");

    // [ag] A replacement client must be able to change the running parent's settings.
    let mut resumed = experimental_client(public).await?;
    let active = request(
        &mut resumed,
        2,
        "thread/resume",
        json!({"threadId": parent}),
    )
    .await?;
    assert_eq!(active["thread"]["id"], parent);
    request(
        &mut resumed,
        3,
        "thread/settings/update",
        json!({
            "threadId": parent, "model": "gpt-5.2", "effort": "high",
            "collaborationMode": {"mode": "plan", "settings": {
                "model": "gpt-5.2", "reasoning_effort": "high", "developer_instructions": null
            }}
        }),
    )
    .await?;
    let settings = request(
        &mut resumed,
        4,
        "thread/resume",
        json!({"threadId": parent}),
    )
    .await?;
    assert_eq!(settings["model"], "gpt-5.2");
    assert_eq!(settings["reasoningEffort"], "high");
    assert_eq!(settings["collaborationMode"]["mode"], "plan");

    let fork = request(
        &mut client,
        5,
        "thread/fork",
        json!({
            "threadId":parent,"ephemeral":ephemeral,"attachToSource":attached,"excludeTurns":true
        }),
    )
    .await?;
    let child = fork["thread"]["id"].as_str().context("missing fork ID")?;
    assert_ne!(child, parent);
    assert_eq!(fork["thread"]["ephemeral"], ephemeral);
    if attached {
        assert_eq!(fork["thread"]["attachedToThreadId"], parent);
    }
    request(&mut client, 6, "thread/inject_items", json!({
        "threadId":child,
        "items":[{"type":"message","role":"developer","content":[{"type":"input_text","text":"Unique side boundary"}]}]
    })).await?;
    let side = request(
        &mut client,
        7,
        "turn/start",
        json!({
            "threadId":child,"input":[{"type":"text","text":"Answer here"}]
        }),
    )
    .await?;
    assert_eq!(completion(&mut client).await?, side["turn"]["id"]);
    let requests = mock.requests().await;
    assert_eq!(requests.len(), 3);
    let body: Value = serde_json::from_slice(&requests[2])?;
    let input = body["input"].to_string();
    assert!(input.contains("History from the parent"));
    assert_eq!(input.matches("Unique side boundary").count(), 1);

    finish.send(()).expect("the parent must still be running");
    assert_eq!(completion(&mut client).await?, pending["turn"]["id"]);
    assert_eq!(reply(&mut updater).await?, "ready");
    let loaded = request(&mut observer, 2, "thread/loaded/list", json!({})).await?;
    let loaded = loaded["data"].as_array().context("successor inventory")?;
    assert!(loaded.iter().any(|id| id == &parent));
    assert!(loaded.iter().any(|id| id == child));
    promote(updater, &mut source, &successor, &private).await?;
    let mut promoted = experimental_client(public).await?;
    let restored = request(
        &mut promoted,
        2,
        "thread/resume",
        json!({"threadId": parent}),
    )
    .await?;
    assert_eq!(restored["model"], settings["model"]);
    assert_eq!(restored["reasoningEffort"], settings["reasoningEffort"]);
    assert_eq!(restored["collaborationMode"]["mode"], "plan");
    assert_eq!(mock.requests().await.len(), 3);
    successor.kill().await?;
    Ok(())
}

enum Recovery {
    Promote,
    Revert,
    RevertAfterPromotion,
}

#[test_case::test_case(Recovery::Promote)]
#[test_case::test_case(Recovery::Revert)]
#[test_case::test_case(Recovery::RevertAfterPromotion)]
#[tokio::test]
async fn ag_handoff_reconnects_after_updater_disconnect(recovery: Recovery) -> Result<()> {
    let home = TempDir::new()?;
    let root = home.path().canonicalize()?;
    let (finish, gate) = oneshot::channel();
    let (mock, _completions) = start_streaming_sse_server(vec![
        vec![stream_chunk(None, "Initial reply")?],
        vec![stream_chunk(Some(gate), "Pending reply")?],
        vec![stream_chunk(None, "Follow-up reply")?],
    ])
    .await;
    create_config_toml(&root, mock.uri(), "never")?;
    let public = app_server_control_socket_path(&root)?;
    let public = public.as_path();
    let private = public.with_file_name("successor.sock");
    let mut source = spawn_server(&root, public)?;
    let mut client = connect_default_daemon_client(public).await?;
    let id = start_thread(&mut client, 2, json!({})).await?.thread.id;
    start_turn(&mut client, 3, &id).await?;
    let initial = completion(&mut client).await?;

    if matches!(recovery, Recovery::RevertAfterPromotion) {
        // The promoted daemon must accept this chat back from its own successor.
        let (next, mut observer, command) = start_successor(&root, &private, &source).await?;
        let updater = handoff(public, &command).await?;
        let loaded = request(&mut observer, 2, "thread/loaded/list", json!({})).await?;
        assert_eq!(loaded["data"], json!([id]));
        promote(updater, &mut source, &next, &private).await?;
        source = next;
        client = connect_default_daemon_client(public).await?;
        let resumed = request(&mut client, 2, "thread/resume", json!({"threadId":id})).await?;
        assert_eq!(resumed["thread"]["id"], id);
    }

    let (mut successor, mut observer, command) = start_successor(&root, &private, &source).await?;
    let mut updater = handoff(public, &command).await?;
    let turn = request(
        &mut client,
        4,
        "turn/start",
        json!({"threadId":id,"input":[{"type":"text","text":"Keep working"}]}),
    )
    .await?;
    let running = &turn["turn"]["id"];
    wait_for_requests(&mock, 2).await?;
    let loaded = request(&mut observer, 2, "thread/loaded/list", json!({})).await?;
    assert_eq!(loaded["data"], json!([id]));

    // Wait until the source handles cancellation before opening either client.
    updater.close(None).await?;
    timeout(DEFAULT_READ_TIMEOUT, async {
        loop {
            let mut status = control(public, "transfer:diagnostics").await?;
            let state: Value = serde_json::from_str(&reply(&mut status).await?)?;
            if state["phase"] == "recovering" {
                assert!(
                    !state["lastFailure"]
                        .as_str()
                        .context("handoff failure")?
                        .is_empty()
                );
                return anyhow::Ok(());
            }
        }
    })
    .await??;
    let mut first = connect_default_daemon_client(public).await?;
    let mut second = connect_default_daemon_client(public).await?;
    for fresh in [&mut first, &mut second] {
        let resumed = request(fresh, 2, "thread/resume", json!({"threadId":id})).await?;
        assert_eq!(resumed["thread"]["id"], id);
        let read = request(
            fresh,
            3,
            "thread/read",
            json!({"threadId":id,"includeTurns":true}),
        )
        .await?;
        let turns = read["thread"]["turns"].as_array().context("active chat")?;
        assert_eq!(turns.len(), 2);
        assert_eq!(&turns[1]["id"], running);
        assert_eq!(turns[1]["status"], "inProgress");
    }

    finish
        .send(())
        .expect("successor still awaits the response");
    for subscriber in [&mut client, &mut first, &mut second] {
        assert_eq!(&completion(subscriber).await?, running);
    }
    let follow_up = match recovery {
        Recovery::Promote => {
            start_turn(&mut first, 4, &id).await?;
            let follow_up = completion(&mut first).await?;
            let retry = handoff(public, &command).await?;
            promote(retry, &mut source, &successor, &private).await?;
            follow_up
        }
        Recovery::Revert | Recovery::RevertAfterPromotion => {
            let mut revert = control(public, "transfer:revert").await?;
            assert_eq!(reply(&mut revert).await?, "reverted");
            let released = request(&mut observer, 3, "thread/loaded/list", json!({})).await?;
            assert_eq!(released["data"], json!([]));
            let mut restored = connect_default_daemon_client(public).await?;
            let loaded = request(&mut restored, 2, "thread/loaded/list", json!({})).await?;
            assert_eq!(loaded["data"], json!([id]));
            let resumed =
                request(&mut restored, 3, "thread/resume", json!({"threadId":id})).await?;
            assert_eq!(resumed["thread"]["id"], id);
            start_turn(&mut restored, 4, &id).await?;
            completion(&mut restored).await?
        }
    };
    let mut final_client = connect_default_daemon_client(public).await?;
    let resumed = request(
        &mut final_client,
        2,
        "thread/resume",
        json!({"threadId":id}),
    )
    .await?;
    assert_eq!(resumed["thread"]["id"], id);
    let turns = resumed["thread"]["turns"]
        .as_array()
        .context("recovered chat")?;
    let ids: Vec<_> = turns.iter().map(|turn| &turn["id"]).collect();
    assert_eq!(ids, [&initial, running, &follow_up]);
    assert_eq!(mock.requests().await.len(), 3);
    successor.kill().await?;
    if source.try_wait()?.is_none() {
        source.kill().await?;
    }
    Ok(())
}
