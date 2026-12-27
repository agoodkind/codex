//! [ag] An unresponsive writer must not consume another handoff deadline.

use super::UpdateRequest;
use crate::Daemon;
use anyhow::Context;
use anyhow::Result;
use std::path::Path;
use tokio::time::Instant;
use tokio::time::timeout_at;

pub(super) async fn negotiate(successor: &Path, source_pid: u32) -> Result<Option<String>> {
    let reply = UpdateRequest::transfer_query(successor, "diagnostics").await?;
    let status = serde_json::from_str::<serde_json::Value>(&reply)?;
    if status["pullRecovery"].as_bool() == Some(true) {
        Ok(Some(crate::recovery_key(source_pid).await?))
    } else {
        Ok(None)
    }
}

pub(super) async fn legacy_writer(socket: &Path) -> bool {
    let Ok(reply) = UpdateRequest::transfer_query(socket, "diagnostics").await else {
        return false;
    };
    let Ok(status) = serde_json::from_str::<serde_json::Value>(&reply) else {
        return false;
    };
    status["pullRecovery"].as_bool() != Some(true)
        && matches!(UpdateRequest::transfer_query(socket, "fallback").await, Ok(reply) if reply == "fallback/v1")
}

// Other processes may use this directory too. The successor checks each saved turn's writer.
fn writer_ids(home: &Path) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(home.join("thread-writer-locks")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut ids = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".lock"))
            && !id.is_empty()
            && !id.starts_with('.')
        {
            ids.push(id.to_owned());
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

pub(super) async fn candidates(daemon: &Daemon, deadline: Instant) -> Vec<String> {
    let scan = async {
        let home = daemon
            .settings_file
            .parent()
            .and_then(Path::parent)
            .context("Missing Codex home")?
            .to_owned();
        let ids = tokio::task::spawn_blocking(move || writer_ids(&home)).await??;
        anyhow::Ok(ids)
    };
    match timeout_at(deadline, scan).await {
        Ok(Ok(ids)) => ids,
        Ok(Err(error)) => {
            tracing::warn!(%error, "Could not identify unattended chats before daemon retirement");
            Vec::new()
        }
        Err(_) => {
            tracing::warn!("The update deadline expired while listing unattended chats");
            Vec::new()
        }
    }
}

// A failed live request must not restart executable verification and spend the deadline again.
pub(super) async fn request<T>(
    deadline: Instant,
    offline: bool,
    request: impl Future<Output = Result<T>>,
) -> Result<Option<T>> {
    match timeout_at(deadline, request).await {
        Ok(Ok(reply)) => Ok(Some(reply)),
        Ok(Err(_)) if offline => {
            tracing::warn!("Live daemon transfer failed. Checking saved turns after retirement.");
            Ok(None)
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
#[path = "offline_tests.rs"]
mod tests;
