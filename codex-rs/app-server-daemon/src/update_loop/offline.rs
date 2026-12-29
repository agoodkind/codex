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

// Older and unresponsive sources still support history recovery without a mirror.
// Once a source advertises support, require confirmation before retiring it.
pub(super) async fn mirror_environment(
    socket: &Path,
    source_pid: u32,
) -> Result<Option<UpdateRequest>> {
    let probe = UpdateRequest::transfer_query(socket, "diagnostics");
    let reply = match tokio::time::timeout(std::time::Duration::from_millis(400), probe).await {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => {
            tracing::warn!(%error, "Could not query the source daemon for environment support");
            return Ok(None);
        }
        Err(_) => {
            tracing::warn!("The source daemon did not answer the environment probe");
            return Ok(None);
        }
    };
    if !serde_json::from_str::<serde_json::Value>(&reply)
        .is_ok_and(|status| status["launchEnvironment"].as_bool() == Some(true))
    {
        return Ok(None);
    }

    let command = format!("handoff:{source_pid}:environment/v1");
    let (mut mirror, response) = UpdateRequest::begin(socket, command).await?;
    anyhow::ensure!(
        response == "routing",
        "The source declined environment synchronization"
    );
    let ready = tokio::time::timeout(std::time::Duration::from_secs(1), mirror.read_reply())
        .await
        .context("Environment synchronization timed out")??;
    anyhow::ensure!(
        ready == "ready",
        "The successor did not confirm the launch environment"
    );
    Ok(Some(mirror))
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

#[cfg(test)]
#[path = "offline_tests.rs"]
mod tests;
