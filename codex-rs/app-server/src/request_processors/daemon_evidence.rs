//! [ag] Record observations for the next turn without copying tool inputs or approvals.

use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::Turn;
use codex_core::CodexThread;
use serde_json::Value;
use serde_json::json;

pub(super) use codex_turn_recovery::evidence::MAX_OPERATIONS;
use codex_turn_recovery::evidence::excerpt;
use codex_turn_recovery::evidence::observed;
use codex_turn_recovery::evidence::pending_request;

pub(super) async fn operations(
    thread: &CodexThread,
    turn: Option<&Turn>,
    requests: &[ServerRequest],
) -> Vec<Value> {
    let mut evidence: Vec<_> = requests
        .iter()
        .take(MAX_OPERATIONS)
        .map(pending_request)
        .collect();
    for terminal in thread
        .list_background_terminals()
        .await
        .into_iter()
        .take(MAX_OPERATIONS)
    {
        evidence.push(json!({
            "id": excerpt(&terminal.item_id), "command": excerpt(&terminal.command),
            "cwd": terminal.cwd, "terminal": terminal.process_id, "status": "running at snapshot"
        }));
    }
    if let Some(turn) = turn {
        evidence.extend(
            turn.item_payloads()
                .rev()
                .filter_map(observed)
                .take(MAX_OPERATIONS),
        );
    }
    evidence
}
