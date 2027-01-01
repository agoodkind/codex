//! [ag] Validate cross-chat tool requests and prepare responses without a running daemon.

pub mod approvals;
pub mod arguments;
pub mod response;
#[cfg(test)]
mod tests;
pub mod wait;

pub const NAMESPACE: &str = "codex_threads";
pub const DELEGATION_TOOLS: &[&str] = &[
    "create_thread",
    "send_message_to_thread",
    "fork_thread",
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    "send_message_to_claude",
];

pub mod delegation; // [ag]
