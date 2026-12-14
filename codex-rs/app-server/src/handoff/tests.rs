//! [ag] A server update changes ownership one conversation at a time.
use super::Destination;
use super::Routes;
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
    routes.transferring.insert(first, Vec::new());
    assert_eq!(routes.destination(client, &resume), Destination::Buffered);
    assert_eq!(routes.destination(client, &queue), Destination::Buffered);
    assert_eq!(routes.destination(client, &other), Destination::Successor);
    assert_eq!(
        routes.transferring.remove(&first).unwrap(),
        vec![(client, resume), (client, queue)]
    );
    routes.local = Some(Default::default());
    assert_eq!(routes.destination(client, &steer), Destination::Successor);
}
