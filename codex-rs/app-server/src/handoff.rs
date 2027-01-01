//! [ag] History-based daemon update recovery and minimal control replies.

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod offline;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use offline::TurnRecovery;
mod transport; // [ag]
pub(crate) use transport::control;
#[cfg(unix)]
pub(crate) use transport::mirror_environment;

use crate::message_processor::MessageProcessor;
use codex_app_server_protocol::RequestId;
use codex_protocol::ThreadId;
use std::collections::HashSet;
use uuid::Uuid;

pub(crate) use codex_turn_recovery::VerifiedTurn;

pub(crate) fn question_id(thread: ThreadId, question: Uuid) -> RequestId {
    RequestId::String(format!("question:{thread}:{question}"))
}

// [ag] Register pending history recoveries before accepting public connections.
#[cfg(any(unix, windows))]
pub(crate) async fn prepare_recovery(processor: &MessageProcessor) -> Vec<String> {
    let owners: HashSet<String> = processor
        .thread_processor
        .thread_manager
        .list_thread_ids()
        .await
        .iter()
        .map(ThreadId::to_string)
        .collect();
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    let journal = processor
        .thread_processor
        .thread_state_manager
        .recovery
        .get()
        .map(|recovery| recovery.prepare(&owners))
        .unwrap_or_default();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let journal = Vec::new();
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    let predecessor_writer = processor
        .thread_processor
        .thread_state_manager
        .recovery
        .get()
        .and_then(|recovery| recovery.predecessor_writer());
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let predecessor_writer: Option<&str> = None;
    let pending_approval_threads = processor
        .thread_processor
        .thread_state_manager
        .daemon_threads
        .load_and_consume_pending_approvals(
            &processor.thread_processor.config.codex_home,
            predecessor_writer,
        );
    let plan = codex_handoff_policy::select(&owners, journal, pending_approval_threads);
    processor
        .thread_processor
        .pending_recovery
        .register(&plan.pending);
    plan.inspect
}

#[cfg(any(unix, windows))]
pub(crate) async fn restore_recovery(processor: &MessageProcessor, inspect: Vec<String>) {
    futures::future::join_all(inspect.into_iter().map(|id| {
        let threads = &processor.thread_processor;
        async move {
            let _completion = threads.pending_recovery.restoring(&id);
            if let Ok(_permit) = processor.turn_admission.admit() {
                threads.recover_from_history(&id, None).await;
            }
        }
    }))
    .await;
}
