//! [ag] History-based daemon update recovery and minimal control replies.

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
mod offline;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use offline::TurnRecovery;

use crate::message_processor::MessageProcessor;
use codex_app_server_protocol::RequestId;
use codex_protocol::ThreadId;
use serde_json::json;
use std::collections::BTreeSet;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) struct VerifiedTurn {
    pub(crate) turn: codex_app_server_transport::daemon_recovery::InterruptedTurn,
    pub(crate) exited_ms: u64,
}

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
    let mut inspect = processor
        .thread_processor
        .thread_state_manager
        .recovery
        .get()
        .map(|recovery| recovery.prepare(&owners))
        .unwrap_or_default();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let mut inspect = Vec::new();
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
    for id in pending_approval_threads {
        if !owners.contains(&id) && !inspect.contains(&id) {
            inspect.push(id);
        }
    }
    let pending: BTreeSet<String> = inspect.iter().cloned().collect();
    processor
        .thread_processor
        .pending_recovery
        .register(&pending);
    inspect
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

// The updater keeps its control connection open until the source exits.
// A disconnect before retirement cancels the mirror without changing admission.
#[cfg(unix)]
pub(crate) async fn mirror_environment(
    socket: std::path::PathBuf,
    started: tokio::sync::oneshot::Sender<()>,
    ready: tokio::sync::oneshot::Sender<()>,
    confirm: tokio::sync::oneshot::Receiver<()>,
) {
    let _mirror = match codex_app_server_transport::mirror_launch_environment(&socket).await {
        Ok(mirror) => mirror,
        Err(error) => {
            tracing::warn!(kind = ?error.kind(), "Cannot synchronize the successor environment");
            return;
        }
    };
    if started.send(()).is_ok() && ready.send(()).is_ok() {
        let _ = confirm.await;
    }
}

pub(crate) async fn control(
    processor: &Arc<MessageProcessor>,
    standby: bool,
    command: &str,
) -> String {
    #[cfg(any(unix, windows))]
    if !standby && command.starts_with("transfer:retire:") {
        processor.turn_admission.begin_drain();
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        let writer = processor
            .thread_processor
            .thread_state_manager
            .recovery
            .get()
            .map(|recovery| recovery.writer().to_owned());
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        let writer = None;
        if let Err(error) = processor
            .thread_processor
            .thread_state_manager
            .daemon_threads
            .save_pending_approvals(&processor.thread_processor.config.codex_home, writer)
            .await
        {
            tracing::warn!(%error, "Could not save pending chat-tool approvals before retirement");
        }
        let manager = &processor.thread_processor.thread_manager;
        futures::future::join_all(manager.list_thread_ids().await.into_iter().map(
            |id| async move {
                if let Ok(thread) = manager.get_thread(id).await {
                    thread.retire_terminals_for_update().await;
                }
            },
        ))
        .await;
        return "retired".into();
    }
    match command {
        "transfer:version" => codex_build_info::runtime_version().to_owned(),
        "transfer:identity" => std::process::id().to_string(),
        "transfer:recovery" => "live/v2".into(),
        "transfer:diagnostics" => json!({
            "launchEnvironment": cfg!(unix),
            "pullRecovery": cfg!(any(target_os = "macos", target_os = "linux", target_os = "windows")),
        })
        .to_string(),
        #[cfg(any(unix, windows))]
        "transfer:counts" if standby => "[0,null]".into(),
        _ => "failed".into(),
    }
}
