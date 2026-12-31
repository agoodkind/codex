//! [ag] Exercise local receipt checks against a scripted app server.

use super::*;
use crate::app_server_session::ThreadParamsMode;
use crate::backend_id::BackendId;
use codex_app_server_client::AppServerClient;
use codex_app_server_client::CloudClient;
use codex_app_server_client::CloudOperation;
use codex_app_server_transport::daemon_recovery::UPGRADE_INTERRUPTION;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::collections::HashMap;

async fn reconcile(
    pending: &[(String, Option<String>)],
    responses: Vec<Value>,
) -> Result<LocalUpdateReceipts> {
    let (client, mut commands, _events) = CloudClient::channel(/*capacity*/ 2);
    let mut session = AppServerSession::new(
        BackendId::new(),
        AppServerClient::Cloud(client),
        ThreadParamsMode::Embedded,
    );
    let id = ThreadId::new();
    let mut lookup = Box::pin(session.local_update_receipts(id, pending));
    for mut response in responses {
        assert!(futures::poll!(&mut lookup).is_pending());
        let command = commands.try_recv()?;
        let CloudOperation::Request(request) = command.operation else {
            panic!("expected a receipt request");
        };
        match *request {
            ClientRequest::ThreadQueueList { params, .. } => {
                assert_eq!(response["queueCursor"].as_str(), params.cursor.as_deref());
            }
            ClientRequest::ThreadRead { params, .. } => {
                assert!(!params.include_turns);
                let status = response;
                response = json!({"thread": {
                    "id": id, "sessionId": id, "historyMode": "paginated", "turns": [],
                    "preview": "", "ephemeral": false, "modelProvider": "openai",
                    "createdAt": 1, "updatedAt": 1, "status": status,
                    "cwd": std::env::current_dir()?, "cliVersion": "test", "source": "cli"
                }});
            }
            ClientRequest::ThreadTurnsList { params, .. } => {
                assert_eq!(params.items_view, Some(TurnItemsView::Full));
                assert_eq!(response["turnCursor"].as_str(), params.cursor.as_deref());
            }
            _ => panic!("unexpected request during receipt lookup"),
        }
        assert!(command.response.send(Ok(Ok(response))).is_ok());
    }
    let std::task::Poll::Ready(result) = futures::poll!(&mut lookup) else {
        panic!("unexpected additional receipt request");
    };
    result
}

#[tokio::test]
async fn ag_local_update_scans_queue_and_settled_turns_by_id() -> Result<()> {
    let pending = [
        ("queued".into(), None),
        ("echoed".into(), Some("old".into())),
        ("lost".into(), Some("old".into())),
        ("running".into(), Some("new".into())),
        ("legacy".into(), Some("legacy-turn".into())),
    ];
    let receipts = reconcile(
        &pending,
        vec![
            json!({"data": [], "nextCursor": "more"}),
            json!({"queueCursor": "more", "data": [{
                "id":"q", "input":[], "clientUserMessageId":"queued"
            }]}),
            json!({"type":"active","activeFlags":[]}),
            json!({"data": [{"id":"new", "status":"inProgress", "items":[],
                "rootTurnId":"root", "clientTurnId":"daemon_recovery:old"}], "nextCursor":"older"}),
            json!({"turnCursor":"older", "data": [
                {"id":"old", "rootTurnId":"root", "status":"interrupted",
                 "error":{"message":UPGRADE_INTERRUPTION}, "items":[
                    {"type":"userMessage", "id":"item", "clientId":"echoed", "content":[]}
                ]},
                {"id":"legacy-turn", "status":"completed", "items":[
                    {"type":"userMessage", "id":"old-item", "content":[]}
                ]}
            ], "nextCursor":"unrelated"}),
        ],
    )
    .await?;
    assert_eq!(
        receipts.confirmed,
        HashSet::from(["queued".into(), "echoed".into()])
    );
    assert_eq!(receipts.missing, HashSet::from(["lost".into()]));
    assert_eq!(
        receipts.continuations,
        HashMap::from([("lost".into(), "new".into())])
    );
    assert!(receipts.retry_later);
    Ok(())
}

#[tokio::test]
async fn ag_local_update_does_not_steer_an_unrelated_turn() -> Result<()> {
    let pending = [("lost".into(), Some("old".into()))];
    for (marker, root, reason) in [
        (None, "root", UPGRADE_INTERRUPTION),
        (Some("daemon_recovery:other"), "root", UPGRADE_INTERRUPTION),
        (Some("daemon_recovery:old"), "other", UPGRADE_INTERRUPTION),
        (Some("daemon_recovery:old"), "root", "Canceled"),
    ] {
        let receipts = reconcile(
            &pending,
            vec![
                json!({"data":[]}),
                json!({"type":"active","activeFlags":[]}),
                json!({"data":[
                    {"id":"new","status":"inProgress","items":[],"rootTurnId":root,"clientTurnId":marker},
                    {"id":"old","status":"interrupted","items":[],"rootTurnId":"root","error":{"message":reason}}
                ]}),
            ],
        )
        .await?;
        assert!(receipts.missing.is_empty());
        assert!(receipts.continuations.is_empty());
        assert!(receipts.retry_later);
    }
    Ok(())
}

#[tokio::test]
async fn ag_local_update_start_requires_idle_and_complete_history() -> Result<()> {
    let pending = [("start".into(), None)];
    for (status, idle) in [
        (json!({"type":"idle"}), true),
        (json!({"type":"active", "activeFlags":[]}), false),
    ] {
        let receipts = reconcile(
            &pending,
            vec![json!({"data":[]}), status, json!({"data":[]})],
        )
        .await?;
        assert_eq!(receipts.missing.contains("start"), idle);
        assert_eq!(receipts.retry_later, !idle);
    }
    for invalid in [
        json!({"data":[{"id":"old","items":[],"status":"completed","itemsView":"summary"}]}),
        json!({"data":[], "nextCursor":"again"}),
    ] {
        let lookup = reconcile(
            &pending,
            vec![
                json!({"data":[]}),
                json!({"type":"idle"}),
                json!({"data":[], "nextCursor":"again"}),
                json!({"turnCursor":"again", "data":invalid["data"], "nextCursor":invalid["nextCursor"]}),
            ],
        )
        .await;
        assert!(lookup.is_err());
    }
    Ok(())
}
