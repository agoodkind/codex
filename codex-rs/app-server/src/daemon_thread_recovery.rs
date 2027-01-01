//! Saves persistent root thread IDs and restores them through the shared internal resume path.
//! Recovery uses normal cold-resume semantics without delaying readiness for runtime loading.
//! Already-loaded runtimes remain owned by their current clients.

use std::io;
use std::path::PathBuf;

use codex_app_server_transport::daemon_recovery;

pub(crate) async fn snapshot(
    path: PathBuf,
    saved: daemon_recovery::RecoverySnapshot,
) -> io::Result<()> {
    // A forced exit must not wait for file I/O in Tokio's blocking pool.
    let (result_tx, result_rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("daemon-snapshot".into())
        .spawn(move || {
            if let Err(error) = daemon_recovery::read_snapshot(&path) {
                let _ = result_tx.send(Err(io::Error::other(format!(
                    "Cannot replace unreadable daemon recovery data at {}. {error}",
                    path.display()
                ))));
                return;
            }
            let result = daemon_recovery::write_snapshot(&path, &saved);
            if result.is_err() {
                // Preserve the prior snapshot outside the automatic replay path.
                let archived = path.with_extension(format!("stale-{}", uuid::Uuid::now_v7()));
                match std::fs::rename(&path, &archived) {
                    Ok(()) => tracing::warn!(
                        path = %archived.display(),
                        "Codex kept an earlier daemon recovery snapshot after a failed write."
                    ),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => tracing::warn!(
                        %error,
                        "Codex could not move an earlier daemon recovery snapshot out of the automatic recovery path."
                    ),
                }
            }
            let _ = result_tx.send(result);
        })?;
    result_rx.await.map_err(io::Error::other)?
}

/// Consume the handoff before serving requests, then restore runtimes in the background.
pub(crate) async fn start_recovery(
    path: PathBuf,
    processor: std::sync::Arc<crate::message_processor::MessageProcessor>,
) -> io::Result<tokio::task::JoinHandle<()>> {
    let candidates = tokio::task::spawn_blocking(move || {
        let candidates = daemon_recovery::read_snapshot(&path).map_err(|error| {
            io::Error::other(format!(
                "Cannot restore daemon recovery data at {}. Repair the file or move it aside before the next daemon start. {error}",
                path.display()
            ))
        })?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(candidates),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(candidates),
            Err(err) => Err(err),
        }
    })
    .await
    .map_err(io::Error::other)??;
    Ok(tokio::spawn(async move {
        processor.restore_daemon_threads(candidates).await;
    }))
}
