use crate::message_processor::MessageProcessor;
use serde_json::json;
use std::sync::Arc;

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
