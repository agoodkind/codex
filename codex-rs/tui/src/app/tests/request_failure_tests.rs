//! [ag] Exercise both visible request failures against an in-memory server.

use super::*;
use crate::app_server_session::SideChatStorage;
use crate::backend_id::BackendId;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudOperation;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::JSONRPCErrorError;
use codex_app_server_protocol::ThreadServerChangedNotification;
use codex_app_server_protocol::ThreadSettingsUpdateParams;
use pretty_assertions::assert_eq;
use std::sync::Mutex;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

#[tokio::test]
async fn ag_request_failure_shows_and_logs_side_chat_owner_and_server_details() {
    static RECORDED: Mutex<Vec<u8>> = Mutex::new(Vec::new());
    let app = make_test_app().await;
    let owner = BackendId::new();
    let parent = ThreadId::new();
    let (client, mut commands, _notices) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        owner,
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Remote,
    );
    server.fork.request_status = app.app_event_tx.request_status.clone();
    let operation = server.sidebar_fork(
        app.local_settings.clone(),
        app.side_fork_config(),
        None,
        parent,
        None,
        SideChatStorage::Temporary,
    );
    drop(server);
    app.app_event_tx.set_thread_server(
        owner.thread(parent),
        ThreadServerChangedNotification {
            thread_id: parent.to_string(),
            version: "0.178.0+ag.4".into(),
            updating: false,
            retiring: true,
        },
    );
    // With just one dispatcher, tracing caches the first caller's thread-local
    // filter. Another test can hit this callsite before our fork fails.
    let _other_thread = tracing::Dispatch::new(tracing_subscriber::registry());
    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(|| RECORDED.make_writer()),
    );
    let _guard = subscriber.set_default();
    let reply = async {
        let command = commands.recv().await.unwrap();
        let CloudOperation::Request(request) = command.operation else {
            panic!("expected a request")
        };
        let ClientRequest::ThreadFork { request_id, .. } = *request else {
            panic!("expected a fork")
        };
        let data = serde_json::json!({
            "reason": "serverUpdating",
            "nested": [{"access_token": "private-value"}],
        });
        command
            .response
            .send(Ok(Err(JSONRPCErrorError {
                code: -32600,
                message: "Update in progress, please wait.".into(),
                data: Some(data),
            })))
            .unwrap();
        request_id
    };
    let (result, request_id) = tokio::join!(operation, reply);
    let message = App::side_start_error_message(&result.unwrap_err());
    let logs = String::from_utf8(RECORDED.lock().unwrap().clone()).unwrap();
    assert!(message.contains("Could not open the side conversation."));
    assert!(message.contains("Retry after the update finishes."));
    for detail in [
        "thread/fork",
        "0.178.0+ag.4",
        codex_build_info::runtime_version(),
        "-32600",
        "serverUpdating",
        "Update in progress, please wait.",
    ] {
        assert!(message.contains(detail), "{message}");
        assert!(logs.contains(detail), "{logs}");
    }
    assert!(logs.contains(&request_id.to_string()), "{logs}");
    assert!(logs.contains(&parent.to_string()), "{logs}");
    assert!(logs.contains("retiring=true"), "{logs}");
    assert!(!logs.contains("private-value"));
    assert!(!message.contains("private-value"));
}

#[tokio::test]
async fn ag_request_failure_reports_settings_cause_without_guessing_from_update_state() {
    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let owner = BackendId::new();
    let id = ThreadId::new();
    let (client, mut commands, _notices) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        owner,
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Remote,
    );
    server.fork.request_status = app.app_event_tx.request_status.clone();
    app.app_event_tx.set_daemon_updating(owner, true);
    while events.try_recv().is_ok() {}
    for (result, reason) in [
        (
            Ok(Err(JSONRPCErrorError {
                code: -32600,
                message: "Try again later".into(),
                data: Some(serde_json::json!({"reason":"serverUpdating"})),
            })),
            "The background server is updating",
        ),
        (
            Ok(Err(JSONRPCErrorError {
                code: -32602,
                message: "Unsupported reasoning effort".into(),
                data: None,
            })),
            "Unsupported reasoning effort",
        ),
        (
            Err(std::io::Error::other("connection closed")),
            "connection closed",
        ),
        (
            Ok(Err(JSONRPCErrorError {
                code: -32603,
                message: "Settings store unavailable".into(),
                data: None,
            })),
            "Settings store unavailable",
        ),
    ] {
        let operation = app.send_thread_settings_update(
            &mut server,
            ThreadSettingsUpdateParams {
                thread_id: id.to_string(),
                model: Some("requested-model".into()),
                ..Default::default()
            },
        );
        let reply = async {
            let command = commands.recv().await.unwrap();
            command.response.send(result).unwrap();
        };
        let (applied, ()) = tokio::join!(operation, reply);
        assert!(!applied);
        let message = next_history_message(&mut events);
        assert!(message.contains("thread/settings/update"), "{message}");
        assert!(message.contains(reason), "{message}");
        assert_eq!(
            message.contains("serverUpdating"),
            reason == "The background server is updating"
        );
    }
}
