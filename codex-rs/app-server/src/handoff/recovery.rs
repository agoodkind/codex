//! [ag] Keep the public socket usable until the private daemon releases its writers.

use super::Router;
use super::bridge;
use anyhow::Result;
use codex_app_server_daemon::SuccessorProcess;
use codex_protocol::ThreadId;
use std::collections::HashSet;
use std::time::Duration;

impl Router {
    pub(super) async fn needs_owner_check(&self, id: ThreadId) -> bool {
        self.routes
            .lock()
            .await
            .returning
            .as_ref()
            .is_some_and(|ids| !ids.contains(&id))
    }

    pub(super) async fn refresh_owners(&self) -> Result<()> {
        let reply = bridge::command(&self.path, "transfer:owners".into()).await?;
        if reply == "failed" {
            // Older private servers require the original routing table until exit.
            tracing::info!("The successor only supports the original handoff protocol");
            return Ok(());
        }
        let ids: HashSet<ThreadId> = serde_json::from_str(&reply)?;
        let mut routes = self.routes.lock().await;
        if routes.returning.as_ref() != Some(&ids) {
            tracing::info!(threads = ?ids, "Preserving private writers during rollback");
            routes.returning = Some(ids);
        }
        Ok(())
    }

    pub(super) async fn wait_for_release(&self, successor: &SuccessorProcess, target: &str) {
        let mut discovered = false;
        let mut requested = false;
        let mut next_check = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            match successor.running().await {
                Ok(false) => return,
                Err(error) => tracing::warn!(%target, "Cannot verify successor exit: {error:#}"),
                Ok(true) => {
                    if !discovered {
                        match self.refresh_owners().await {
                            Ok(()) => discovered = true,
                            Err(error) => {
                                tracing::warn!(%target, "Cannot read successor writers: {error:#}")
                            }
                        }
                    }
                    // A disconnected updater may never request shutdown. An existing
                    // update reservation or a running turn prevents an idle restart.
                    if !requested && tokio::time::Instant::now() >= next_check {
                        match successor.stop_if_idle(&self.path).await {
                            Ok(accepted) => requested = accepted,
                            Err(error) => {
                                tracing::warn!(%target, "Cannot finish an idle rollback: {error:#}")
                            }
                        }
                        next_check = tokio::time::Instant::now() + Duration::from_secs(5);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }
}
