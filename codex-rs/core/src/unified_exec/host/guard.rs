//! [ag] A worker needs at least one live daemon to enforce network revocation.
//! During handoff the new daemon registers its permit before the old daemon exits.
use super::{Link, receive, send};
use anyhow::{Result, ensure};
use codex_http_client::NetworkPermit;
use futures::{StreamExt, stream::FuturesUnordered};
use serde::{Deserialize, Serialize};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::time::timeout;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
pub(in crate::unified_exec) struct Guard {
    path: PathBuf,
    key: Uuid,
}

impl Guard {
    pub(in crate::unified_exec) async fn register(&self, permit: NetworkPermit) -> Result<()> {
        permit.check()?;
        let mut link = Link::new(UnixStream::connect(&self.path).await?);
        send(&mut link.writer, &self.key).await?;
        ensure!(
            receive::<bool>(&mut link.reader).await?,
            "Worker refused network permission"
        );
        permit.check()?;
        tokio::spawn(async move {
            tokio::select! {
                _ = permit.revoked() => {
                    if send(&mut link.writer, &false).await.is_err() {
                        tracing::warn!("Cannot report network revocation to worker");
                    }
                }
                _ = link.reader.next_line() => {}
            }
        });
        Ok(())
    }
}

pub(super) async fn authorize(link: &mut Link, permit: NetworkPermit) -> Result<()> {
    let guard = receive::<Guard>(&mut link.reader).await?;
    guard.register(permit).await
}

pub(super) struct Watch {
    _directory: tempfile::TempDir,
    listener: UnixListener,
    pub(super) guard: Guard,
    first: Link,
}

async fn monitor(mut link: Link) -> bool {
    // Any message revokes the operation. EOF only retires this daemon's permit.
    !matches!(link.reader.next_line().await, Ok(None))
}

async fn accept(listener: &UnixListener, key: Uuid) -> Result<Link> {
    loop {
        let (socket, _) = listener.accept().await?;
        let mut link = Link::new(socket);
        if matches!(timeout(Duration::from_secs(3),receive::<Uuid>(&mut link.reader)).await,Ok(Ok(value)) if value==key)
        {
            send(&mut link.writer, &true).await?;
            return Ok(link);
        }
    }
}

impl Watch {
    pub(super) async fn start(link: &mut Link) -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("cp-")
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let guard = Guard {
            path: directory.path().join("p"),
            key: Uuid::new_v4(),
        };
        let listener = UnixListener::bind(&guard.path)?;
        send(&mut link.writer, &guard).await?;
        let first = tokio::select! {
            _ = link.reader.next_line() => anyhow::bail!("Owner disconnected before authorizing worker"),
            first = accept(&listener,guard.key) => first?,
        };
        Ok(Self {
            _directory: directory,
            listener,
            guard,
            first,
        })
    }

    pub(super) async fn revoked(self) {
        let mut owners = FuturesUnordered::new();
        owners.push(monitor(self.first));
        loop {
            tokio::select! {
                biased;
                event = owners.next() => {
                    if event != Some(false) || owners.is_empty() { return }
                }
                result = accept(&self.listener,self.guard.key) => match result {
                    Ok(link) => owners.push(monitor(link)),
                    Err(_) => return,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codex_http_client::{DestinationPolicy, NetworkPolicyController};

    #[tokio::test(start_paused = true)]
    async fn ag_live_policy_revocation_stops_attached_worker() -> Result<()> {
        let controller = NetworkPolicyController::default();
        let policy = controller.policy();
        assert!(controller.publish(policy.revision(), DestinationPolicy::Unrestricted));
        let (left, right) = UnixStream::pair()?;
        let mut owner = Link::new(left);
        let mut worker = Link::new(right);
        let (watch, registered) = tokio::join!(
            Watch::start(&mut worker),
            authorize(&mut owner, policy.acquire_for_unsupported_sdk()?)
        );
        registered?;
        let watch = watch?;
        let successor = watch.guard.clone();
        let task = tokio::spawn(watch.revoked());
        successor
            .register(policy.acquire_for_unsupported_sdk()?)
            .await?;
        assert!(!task.is_finished());
        policy.invalidate();
        task.await?;
        assert!(policy.acquire_for_unsupported_sdk().is_err());
        Ok(())
    }
}
