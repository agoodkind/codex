//! [ag] Validate cross-chat tool requests and prepare responses without a running daemon.

pub mod approvals;
pub mod arguments;
pub mod response;
#[cfg(test)]
mod tests;
pub mod wait;

pub const SEND_TO_THREAD: &str = concat!(
    "Send a message to an existing Codex chat. An active chat receives it during work. An idle chat starts a turn. Acceptance does not confirm that the model read it. Omit model unless the user explicitly requests an override. ",
    include_str!("coordination.md")
);

pub const SEND_TO_CLAUDE: &str = concat!(
    "Send plain text to a local Claude Code chat by exact sessionId from list_claude_sessions, a Claude mention or an incoming message. Send only when requested. A successful write does not confirm the recipient read it. ",
    include_str!("coordination.md")
);

pub const NAMESPACE: &str = "codex_threads";
pub const DELEGATION_TOOLS: &[&str] = &[
    "create_thread",
    "send_message_to_thread",
    "fork_thread",
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    "send_message_to_claude",
];

pub mod delegation; // [ag]
