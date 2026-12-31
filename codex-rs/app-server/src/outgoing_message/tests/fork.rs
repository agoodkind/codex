use super::*;
use pretty_assertions::assert_eq;

// [ag] A connection receives its own assignment after each successful attachment.
#[tokio::test]
async fn ag_managed_server_announces_thread_owner_and_suppresses_retirement_close() {
    let (tx, mut rx) = mpsc::channel::<OutgoingEnvelope>(4);
    let outgoing =
        OutgoingMessageSender::new(tx, codex_analytics::AnalyticsEventsClient::disabled());
    let response = json!({
        "thread": {
            "id": "new-thread", "sessionId": "original", "preview": "", "ephemeral": false,
            "modelProvider": "openai", "createdAt": 1, "updatedAt": 1,
            "status": { "type": "idle" }, "cwd": "/tmp", "cliVersion": "0.0.0",
            "source": "exec", "turns": []
        },
        "model": "gpt-5", "modelProvider": "openai", "cwd": "/tmp",
        "approvalPolicy": "on-request", "approvalsReviewer": "user",
        "sandbox": { "type": "workspaceWrite", "writableRoots": ["/tmp"] }
    });
    outgoing.set_retiring(false);
    outgoing
        .send_response_as(
            ConnectionRequestId {
                connection_id: ConnectionId(42),
                request_id: RequestId::String(format!("resume:{}", uuid::Uuid::now_v7())),
            },
            ClientResponsePayload::ThreadResume(serde_json::from_value(response.clone()).unwrap()),
        )
        .await;
    assert!(matches!(
        rx.try_recv().unwrap(),
        OutgoingEnvelope::ToConnection {
            message: OutgoingMessage::Response(_),
            ..
        }
    ));
    assert!(rx.is_empty());

    for (retiring, payload) in [
        (
            false,
            ClientResponsePayload::ThreadStart(serde_json::from_value(response.clone()).unwrap()),
        ),
        (
            true,
            ClientResponsePayload::ThreadResume(serde_json::from_value(response.clone()).unwrap()),
        ),
        (
            false,
            ClientResponsePayload::ThreadFork(serde_json::from_value(response).unwrap()),
        ),
    ] {
        outgoing.set_retiring(retiring);
        let recipient = ConnectionId(42);
        outgoing
            .send_response_as(
                ConnectionRequestId {
                    connection_id: recipient,
                    request_id: RequestId::String("resume:client".into()),
                },
                payload,
            )
            .await;
        assert!(matches!(
            rx.try_recv().unwrap(),
            OutgoingEnvelope::ToConnection {
                message: OutgoingMessage::Response(_),
                ..
            }
        ));
        let OutgoingEnvelope::ToConnection {
            connection_id,
            message: OutgoingMessage::AppServerNotification(envelope),
            ..
        } = rx.try_recv().unwrap()
        else {
            panic!("expected the thread owner after the response");
        };
        assert_eq!(connection_id, recipient);
        let ServerNotification::ThreadServerChanged(status) = envelope.notification else {
            panic!("expected thread/server/changed");
        };
        assert_eq!(status.thread_id, "new-thread");
        assert_eq!(status.version, codex_build_info::runtime_version());
        assert_eq!(status.retiring, retiring);
        assert!(!status.updating);
        outgoing
            .send_server_notification(ServerNotification::ThreadClosed(
                codex_app_server_protocol::ThreadClosedNotification {
                    thread_id: status.thread_id,
                },
            ))
            .await;
        assert_eq!(rx.try_recv().is_ok(), !retiring);
    }
}
