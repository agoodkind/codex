//! [ag] Reuse the initialized connection while the local daemon still owns its socket.

use crate::AppServerTarget;
use codex_app_server_client::AppServerClient;

pub(crate) struct CheckedDaemon {
    client: AppServerClient,
    #[cfg(unix)]
    socket: Option<(u64, u64)>,
}

impl CheckedDaemon {
    pub(super) async fn connect(
        target: &AppServerTarget,
        config: &crate::legacy_core::config::Config,
    ) -> color_eyre::Result<Self> {
        #[cfg(unix)]
        let socket = socket_identity(target);
        let client = target.connect_session(config).await?;
        Ok(Self {
            client,
            #[cfg(unix)]
            socket,
        })
    }

    pub(super) fn client(&self) -> &AppServerClient {
        &self.client
    }

    pub(crate) fn into_current(self, target: &AppServerTarget) -> Option<AppServerClient> {
        if !matches!(target, AppServerTarget::LocalDaemon { .. }) {
            return None;
        }
        // A rolling update can replace the socket during launch environment synchronization.
        #[cfg(unix)]
        if self.socket.is_none() || self.socket != socket_identity(target) {
            return None;
        }
        Some(self.client)
    }
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(unix)]
fn socket_identity(target: &AppServerTarget) -> Option<(u64, u64)> {
    use codex_app_server_client::RemoteAppServerEndpoint;
    use std::os::unix::fs::MetadataExt;

    let AppServerTarget::LocalDaemon { endpoint, .. } = target else {
        return None;
    };
    match endpoint {
        RemoteAppServerEndpoint::UnixSocket { socket_path } => {
            let metadata = std::fs::metadata(socket_path.as_path()).ok()?;
            Some((metadata.dev(), metadata.ino()))
        }
        RemoteAppServerEndpoint::WebSocket { .. } => None,
    }
}
