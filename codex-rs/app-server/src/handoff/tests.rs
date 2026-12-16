//! [ag] A server update changes ownership one conversation at a time.
use super::Destination;
use super::Dispatch;
use super::Routes;
use crate::turn_admission::TurnAdmission;
use codex_app_server_protocol::JSONRPCMessage;
use codex_app_server_protocol::JSONRPCRequest;
use codex_app_server_protocol::RequestId;
use codex_app_server_transport::ConnectionId;
use codex_protocol::ThreadId;
use pretty_assertions::assert_eq;
use serde_json::json;

#[test]
fn ag_handoff_buffers_only_the_chat_changing_servers() {
    let first = ThreadId::new();
    let second = ThreadId::new();
    let client = ConnectionId(3);
    let mut routes = Routes::default();
    let request = |method: &str, params| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(2),
            method: method.to_string(),
            params: Some(params),
            trace: None,
        })
    };
    let start = request("thread/start", json!({}));
    let steer = request(
        "turn/steer",
        json!({"threadId":first,"expectedTurnId":"original"}),
    );
    let queue = request(
        "thread/queue/add",
        json!({"threadId":first,"clientUserMessageId":"next"}),
    );
    let other = request("turn/start", json!({"threadId":second}));
    let resume = request("thread/resume", json!({"threadId":first}));
    assert_eq!(routes.destination(client, &start), Destination::Local);
    routes.local = Some([first].into());
    assert_eq!(routes.destination(client, &start), Destination::Successor);
    assert_eq!(routes.destination(client, &steer), Destination::Local);
    assert_eq!(routes.destination(client, &queue), Destination::Local);
    routes.live = true;
    assert_eq!(routes.destination(client, &queue), Destination::Queue);
    assert_eq!(routes.destination(client, &steer), Destination::Local);
    routes.transferring.insert(first, Vec::new());
    assert_eq!(routes.destination(client, &resume), Destination::Buffered);
    assert_eq!(routes.destination(client, &queue), Destination::Buffered);
    assert_eq!(routes.destination(client, &other), Destination::Successor);
    assert_eq!(
        routes
            .transferring
            .remove(&first)
            .unwrap()
            .into_iter()
            .map(|entry| (entry.client, entry.message()))
            .collect::<Vec<_>>(),
        vec![(client, resume), (client, queue)]
    );
    routes.local = Some(Default::default());
    assert_eq!(routes.destination(client, &steer), Destination::Successor);
}

#[tokio::test]
async fn ag_pending_requests_share_capacity_and_release_it_on_disconnect() {
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let first = ThreadId::new();
    let second = ThreadId::new();
    let request = |id, text: &str| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(1),
            method: "turn/start".into(),
            params: Some(json!({"threadId":id,"text":text})),
            trace: None,
        })
    };
    let small = request(first, "small");
    let large = request(second, &"x".repeat(256));
    let limit = serde_json::to_vec(&large).unwrap().len();
    let mut routes = router.routes.lock().await;
    routes.local = Some([first, second].into());
    routes.transferring.insert(first, Vec::new());
    routes.transferring.insert(second, Vec::new());
    routes.budget = super::pending::Budget::new(2, limit);
    let one = ConnectionId(1);
    let two = ConnectionId(2);
    assert_eq!(routes.destination(one, &small), Destination::Buffered);
    assert_eq!(routes.destination(two, &large), Destination::Full);
    assert_eq!(routes.destination(two, &small), Destination::Buffered);
    assert_eq!(routes.destination(one, &small), Destination::Full);
    drop(routes);
    router.close(one).await;
    let routes = router.routes.lock().await;
    assert_eq!(routes.transferring[&first].len(), 1);
    assert_eq!(routes.transferring[&first][0].client, two);
    drop(routes);
    router.close(two).await;
    let mut routes = router.routes.lock().await;
    assert_eq!(routes.destination(two, &large), Destination::Buffered);
}

#[tokio::test(start_paused = true)]
async fn ag_unconfirmed_ownership_stops_without_replaying_the_turn() {
    let home = tempfile::tempdir().unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let mut router = super::Router::new(home.path().join("absent.sock"), tx);
    router.live = true;
    router.epoch = Some(super::Epoch {
        source: 1,
        target: 2,
        generation: 1,
    });
    let start = tokio::time::Instant::now();
    let error = router
        .resolve_release(ThreadId::new(), true)
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Cannot confirm handoff ownership")
    );
    assert_eq!(start.elapsed(), std::time::Duration::from_millis(1750));
}

// [ag] Simulate the successor recording a decision before the connection closes.
#[tokio::test]
async fn ag_rollback_checks_ownership_after_losing_a_receipt() -> anyhow::Result<()> {
    use super::Command;
    use futures::SinkExt;
    use futures::StreamExt;
    use tokio_tungstenite::tungstenite::Message;

    let home = tempfile::tempdir()?;
    let path = home.path().join("successor.sock");
    let mut listener = codex_uds::UnixListener::bind(&path).await?;
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let mut router = super::Router::new(path, tx);
    router.live = true;
    let running = ThreadId::new();
    let released = ThreadId::new();
    let server = async {
        for (command, reply) in [
            (Command::Resume(running), None),
            (Command::Status(running), Some("running")),
            (Command::Discard(released), None),
            (Command::Status(released), Some("released")),
        ] {
            let mut socket = tokio_tungstenite::accept_async(listener.accept().await?).await?;
            let request = socket.next().await.unwrap()?.into_text()?;
            assert_eq!(
                request.as_str(),
                format!("transfer:{}", serde_json::to_string(&command)?)
            );
            if let Some(reply) = reply {
                socket.send(Message::Text(reply.into())).await?;
            }
        }
        anyhow::Ok(())
    };
    let client = async {
        assert_eq!(router.command(Command::Resume(running)).await?, "running");
        assert_eq!(
            router.command(Command::Discard(released)).await?,
            "released"
        );
        anyhow::Ok(())
    };
    tokio::try_join!(server, client)?;
    Ok(())
}

#[tokio::test]
async fn ag_rollback_keeps_the_private_writer_until_exit() {
    use tokio_util::sync::CancellationToken;

    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let local = ThreadId::new();
    let root = ThreadId::new();
    let child = ThreadId::new();
    let resume = |id: ThreadId| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(1),
            method: "thread/resume".into(),
            params: Some(json!({"threadId": id})),
            trace: None,
        })
    };
    let public = ConnectionId(1);
    let private = ConnectionId(2);
    let keep = CancellationToken::new();
    let reconnect = CancellationToken::new();
    for (client, token) in [(public, &keep), (private, &reconnect)] {
        let (writer, _messages) = tokio::sync::mpsc::channel(1);
        router.open(client, writer, Some(token.clone())).await;
    }
    {
        let mut routes = router.routes.lock().await;
        routes.local = Some([local].into());
        routes.returning = Some([root, child].into());
        routes.peers.get_mut(&private).unwrap().owns_successor_chat = true;
        for id in [root, child] {
            assert_eq!(
                routes.destination(private, &resume(id)),
                Destination::Successor
            );
        }
        for id in [local, ThreadId::new()] {
            assert_eq!(routes.destination(public, &resume(id)), Destination::Local);
        }
        assert!(!reconnect.is_cancelled());
    }
    router.finish_rollback().await;
    assert!(reconnect.is_cancelled());
    assert!(!keep.is_cancelled());
    assert!(matches!(
        router
            .route(&TurnAdmission::default(), public, &resume(root))
            .await,
        Dispatch::Local(None)
    ));
}

#[test]
fn ag_reverse_handoff_commits_only_the_acknowledged_tree() {
    let mut routes = Routes {
        local: Some(Default::default()),
        ..Default::default()
    };
    let parent = ThreadId::new();
    let child = ThreadId::new();
    let other = ThreadId::new();
    let turn = |id: ThreadId| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(1),
            method: "turn/start".into(),
            params: Some(json!({"threadId":id})),
            trace: None,
        })
    };
    routes.recovery.returning = true;
    routes
        .recovery
        .begin_return(parent, [parent, child].into_iter());
    routes.recovery.begin_return(other, [other].into_iter());
    routes.return_result(parent, "running");
    let client = ConnectionId(1);
    assert_eq!(routes.destination(client, &turn(child)), Destination::Local);
    assert!(routes.recovery.loading(other));
    assert_eq!(
        routes.destination(client, &turn(other)),
        Destination::Successor
    );
    routes.return_result(other, "released");
    assert!(!routes.recovery.loading(other));
    assert_eq!(
        routes.destination(client, &turn(other)),
        Destination::Successor
    );
}

#[tokio::test]
async fn ag_cold_resume_reports_a_managed_transfer_without_replaying_the_request() {
    use codex_app_server_transport::OutgoingMessage;
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let id = ThreadId::new();
    let client = ConnectionId(4);
    let (writer, mut replies) = tokio::sync::mpsc::channel(1);
    router.open(client, writer, None).await;
    {
        let mut routes = router.routes.lock().await;
        routes.live = true;
        routes.local = Some([id].into());
        routes.transferring.insert(id, Vec::new());
        routes.recovery.epoch = Some(super::Epoch {
            source: 1,
            target: 2,
            generation: 1,
        });
    }
    let resume = JSONRPCMessage::Request(JSONRPCRequest {
        id: RequestId::Integer(6),
        method: "thread/resume".into(),
        params: Some(json!({"threadId":id})),
        trace: None,
    });
    let admission = TurnAdmission::default();
    // An available slot lets cold resume wait for the new writer like any other
    // operation. An exhausted buffer must still give a retryable error.
    assert!(matches!(
        router.route(&admission, client, &resume).await,
        Dispatch::Handled
    ));
    assert!(replies.try_recv().is_err());
    {
        let mut routes = router.routes.lock().await;
        let pending = routes.transferring.get_mut(&id).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].message(), resume);
        pending.clear();
        routes.budget = super::pending::Budget::new(0, 0);
    }
    assert!(matches!(
        router.route(&admission, client, &resume).await,
        Dispatch::Handled
    ));
    let OutgoingMessage::Forwarded(message) = replies.try_recv().unwrap().message else {
        panic!("Expected a resume refusal");
    };
    let JSONRPCMessage::Error(error) = *message else {
        panic!("Expected a temporary update error");
    };
    assert_eq!(error.id, RequestId::Integer(6));
    assert_eq!(
        error.error.data,
        Some(json!({"reason":"serverUpdating","updateId":"1-2","threadId":id}))
    );
    assert!(router.routes.lock().await.transferring[&id].is_empty());
}

#[tokio::test]
async fn ag_handoff_keeps_one_question_answer_after_disconnect() {
    use codex_app_server_protocol::JSONRPCResponse;
    use codex_app_server_protocol::ServerRequestPayload;
    use codex_app_server_protocol::ToolRequestUserInputParams;
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let admission = TurnAdmission::default();
    let thread = ThreadId::new();
    let client = ConnectionId(7);
    let id = super::question::id(thread, uuid::Uuid::new_v4());
    let (sender, _receiver) = tokio::sync::mpsc::channel(1);
    let outgoing = crate::outgoing_message::OutgoingMessageSender::new(
        sender,
        codex_analytics::AnalyticsEventsClient::disabled(),
    );
    let payload = ServerRequestPayload::ToolRequestUserInput(ToolRequestUserInputParams {
        thread_id: thread.to_string(),
        turn_id: "turn".into(),
        item_id: "choice".into(),
        questions: vec![],
        is_blocking: true,
        auto_resolution_ms: None,
    });
    let (_, response) = outgoing
        .send_with_id(Some(&[]), payload, Some(thread), id.clone())
        .await;
    let answer = |value| {
        JSONRPCMessage::Response(JSONRPCResponse {
            id: id.clone(),
            result: json!({"answers":{"color":{"answers":[value]}}}),
        })
    };
    let _pause = admission.pause_for_handoff().unwrap();
    admission.allow_local([thread]);
    router.routes.lock().await.local = Some([thread].into());
    let Dispatch::Local(Some(permit)) = router.route(&admission, client, &answer("before")).await
    else {
        panic!("expected a reply guard");
    };
    assert!(!router.reserve(&admission, thread).await);
    drop(permit);
    assert!(router.reserve(&admission, thread).await);
    for (client, value) in [(client, "Blue"), (ConnectionId(8), "Green")] {
        assert!(matches!(
            router.route(&admission, client, &answer(value)).await,
            Dispatch::Handled
        ));
    }
    router.close(client).await;
    router.defer(&admission, thread, &outgoing).await;
    assert_eq!(
        response.await.unwrap().unwrap(),
        json!({"answers":{"color":{"answers":["Blue"]}}})
    );
    assert!(!outgoing.has_pending_requests().await);
}

#[tokio::test]
async fn ag_handoff_keeps_fork_and_side_context_on_one_writer() {
    let (tx, _rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let admission = TurnAdmission::default();
    let parent = ThreadId::new();
    let side = ThreadId::new();
    let client = ConnectionId(7);
    let request = |method: &str, id: ThreadId| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(1),
            method: method.to_string(),
            params: Some(json!({"threadId":id})),
            trace: None,
        })
    };
    let pause = admission.pause_for_handoff().unwrap();
    admission.allow_local([parent, side]);
    router.routes.lock().await.local = Some([parent, side].into());
    let fork = request("thread/fork", parent);
    let inject = request("thread/inject_items", side);
    let Dispatch::Local(Some(fork_request)) = router.route(&admission, client, &fork).await else {
        panic!("expected the parent owner to accept a fork");
    };
    assert!(!router.reserve(&admission, parent).await);
    let Dispatch::Local(Some(context)) = router.route(&admission, client, &inject).await else {
        panic!("expected the side chat owner to accept its context");
    };
    drop(fork_request);
    assert!(router.reserve(&admission, parent).await);
    assert!(matches!(
        router.route(&admission, client, &fork).await,
        Dispatch::Handled
    ));
    assert_eq!(router.routes.lock().await.transferring[&parent].len(), 1);
    // A second update cannot release a chat with a request from the previous one.
    drop(pause);
    let _retry = admission.pause_for_handoff().unwrap();
    admission.allow_local([side]);
    assert!(!router.reserve(&admission, side).await);
    drop(context);
    assert!(router.reserve(&admission, side).await);
}

// [ag] A turn can win the race before release or arrive while Core checks the mailbox.
#[tokio::test]
async fn ag_handoff_accepts_idle_input_before_release() {
    use crate::turn_admission::ChatRequest;
    use codex_app_server_transport::TransportEvent;
    use codex_extension_api::TurnStartAdmission;

    let (tx, mut rx) = tokio::sync::mpsc::channel(super::MAX_REQUESTS);
    let router = super::Router::new("unused".into(), tx);
    let id = ThreadId::new();
    let client = ConnectionId(4);
    let admission = TurnAdmission::default();
    let _pause = admission.pause_for_handoff().unwrap();
    admission.allow_local([id]);
    router.routes.lock().await.local = Some([id].into());
    let start = |n| {
        JSONRPCMessage::Request(JSONRPCRequest {
            id: RequestId::Integer(n),
            method: "turn/start".into(),
            params: Some(json!({"threadId": id})),
            trace: None,
        })
    };
    assert!(admission.admit_user_turn_start(id).is_none());
    let child = ThreadId::new();
    admission.allow_local([child]);
    let child_steer = admission.admit_local(child, ChatRequest::Continue).unwrap();
    assert!(!router.reserve_tree(&admission, &[id, child]).await);
    let request = admission.admit_local(id, ChatRequest::Start).unwrap();
    drop(child_steer);
    let core = admission.admit_user_turn_start(id).unwrap();
    assert!(admission.admit_turn_start().is_none());
    assert!(admission.admit_user_turn_start(ThreadId::new()).is_none());
    drop(request);
    assert!(!router.reserve(&admission, id).await);
    drop(core);
    assert!(router.reserve(&admission, id).await);
    assert!(admission.admit_local(id, ChatRequest::Start).is_err());
    for n in 1..=2 {
        assert!(matches!(
            router.route(&admission, client, &start(n)).await,
            Dispatch::Handled
        ));
    }
    let (sender, _receiver) = tokio::sync::mpsc::channel(1);
    let outgoing = crate::outgoing_message::OutgoingMessageSender::new(
        sender,
        codex_analytics::AnalyticsEventsClient::disabled(),
    );
    router.defer(&admission, id, &outgoing).await;
    for n in 1..=2 {
        let TransportEvent::IncomingMessage {
            connection_id,
            message,
        } = rx.try_recv().unwrap().into_event()
        else {
            panic!("expected a buffered message");
        };
        assert_eq!(connection_id, client);
        assert_eq!(message, start(n));
        let Dispatch::Local(Some(_permit)) = router.route(&admission, client, &message).await
        else {
            panic!("expected local dispatch");
        };
        assert!(admission.admit_user_turn_start(id).is_some());
    }
    assert!(rx.try_recv().is_err());
    assert!(router.reserve(&admission, id).await);
    router.finish(id).await.unwrap();
    assert_eq!(
        router.routes.lock().await.destination(client, &start(3)),
        Destination::Successor
    );
    assert!(admission.admit_local(id, ChatRequest::Start).is_err());
}
