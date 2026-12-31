use super::*;
use pretty_assertions::assert_eq;

#[test]
fn ag_command_evidence_limits_output_and_excludes_credentials() {
    let item: ThreadItemPayload = serde_json::from_value(json!({
        "type":"commandExecution","id":"command-1","command":"curl -H 'Authorization: private'",
        "cwd":"/work","status":"inProgress","processId":"128",
        "commandActions":[],"aggregatedOutput":"é".repeat(1024)
    }))
    .expect("command");
    let observations = operations(&[], std::iter::empty(), std::iter::once(&item));
    let evidence = observations.first().expect("command evidence");
    assert_eq!(evidence["id"], "command-1");
    assert_eq!(evidence["command"], "[redacted]");
    assert_eq!(evidence["terminal"], "128");
    assert_eq!(evidence["output"], format!("{}…", "é".repeat(256)));
}

#[test]
fn ag_turn_evidence_reserves_space_for_requests_and_terminals_before_recent_items() {
    let request = serde_json::from_value(json!({
        "method": "account/chatgptAuthTokens/refresh",
        "id": 8,
        "params": {"reason": "unauthorized", "previousAccountId": "private"}
    }))
    .expect("authentication request");
    let terminal = BackgroundTerminal {
        item_id: "shell".into(),
        command: "show secret".into(),
        process_id: "21".into(),
        cwd: PathUri::parse("file:///work").expect("terminal directory"),
    };
    let messages = (0..MAX_OPERATIONS)
        .map(|index| {
            serde_json::from_value(json!({
                "type": "agentMessage", "id": index.to_string(), "text": "progress"
            }))
            .expect("assistant message")
        })
        .collect::<Vec<_>>();
    let evidence = operations(&[request], std::iter::once(terminal), messages.iter());
    assert_eq!(evidence.len(), MAX_OPERATIONS);
    assert_eq!(
        evidence[0],
        json!({"request_id": 8, "pending": "authentication"})
    );
    assert_eq!(evidence[1]["command"], "[redacted]");
    assert_eq!(evidence[2]["id"], (MAX_OPERATIONS - 1).to_string());
    assert_eq!(evidence[MAX_OPERATIONS - 1]["id"], "2");
}
