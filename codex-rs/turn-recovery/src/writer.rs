//! [ag] Match a persisted turn against the previous daemon and session identity.

use codex_app_server_transport::daemon_recovery::InterruptedTurn;
use codex_app_server_transport::daemon_recovery::UpgradeContext;
use codex_protocol::ThreadId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashSet;

pub struct VerifiedTurn {
    pub turn: InterruptedTurn,
    pub exited_ms: u64,
}

#[derive(Serialize, Deserialize)]
pub struct Saved {
    pub writer: String,
    pub thread_id: ThreadId,
    pub turn_id: String,
    pub turn: InterruptedTurn,
}

pub struct Predecessor {
    pub writer: String,
    pub update_id: String,
    pub exited_ms: u64,
    pub transferred: HashSet<String>,
}

pub fn should_register(
    ephemeral: bool,
    session_source: &codex_protocol::protocol::SessionSource,
) -> bool {
    !ephemeral && !session_source.is_non_root_agent()
}

impl Saved {
    pub fn for_writer(
        self,
        source: &Predecessor,
        id: ThreadId,
        expected: Option<&str>,
    ) -> Option<VerifiedTurn> {
        if self.writer != source.writer
            || self.thread_id != id
            || self.turn_id != self.turn.turn_id
            || expected.is_some_and(|turn| turn != self.turn_id)
            || self.turn.local_environment.is_none()
        {
            return None;
        }
        let mut turn = self.turn;
        turn.upgrade = Some(UpgradeContext {
            update_id: source.update_id.clone(),
            thread_id: id.to_string(),
            settings: serde_json::Value::Null,
            operations: Vec::new(),
            children: Vec::new(),
        });
        Some(VerifiedTurn {
            turn,
            exited_ms: source.exited_ms,
        })
    }
}
