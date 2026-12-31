//! [ag] Record observations for the next turn without copying tool inputs or approvals.

use codex_app_server_protocol::ServerRequest;
use codex_app_server_protocol::Turn;
use codex_core::CodexThread;
use codex_turn_evidence::BackgroundTerminal;
use serde_json::Value;

pub(super) async fn operations(
    thread: &CodexThread,
    turn: Option<&Turn>,
    requests: &[ServerRequest],
) -> Vec<Value> {
    let terminals = thread
        .list_background_terminals()
        .await
        .into_iter()
        .map(|terminal| BackgroundTerminal {
            item_id: terminal.item_id,
            process_id: terminal.process_id,
            command: terminal.command,
            cwd: terminal.cwd,
        });
    codex_turn_evidence::operations(
        requests,
        terminals,
        turn.into_iter().flat_map(Turn::item_payloads),
    )
}
