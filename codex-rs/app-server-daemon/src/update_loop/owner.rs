//! [ag] Choose one installer for the package that terminals and the daemon share.
//! The managed updater installs every release while the daemon or the updater runs.

use super::TARGET;
use crate::Daemon;
use crate::UpdateStatus;
use crate::fork_release::fork_version;
use crate::settings::DaemonSettings;
use crate::update_loop::manual_update;
use crate::update_loop::selected_release;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_daemon_updates::handoff::install::SharedInstall;
use std::path::Path;
use tokio::io::AsyncWriteExt;

// Same frame length as the other requests. Older updaters discard it and keep their schedule.
pub(crate) const RELEASE_REQUEST: &[u8; 7] = b"newrel\n";

/// Ask the managed updater to install `version`. Return false if the caller must install it.
pub(crate) async fn request_release(cli: &Path, version: &str, manual: bool) -> Result<bool> {
    let daemon = Daemon::from_environment()?.current_installation()?;
    let Ok((root, _, installed)) = selected_release(&daemon) else {
        return Ok(false);
    };
    let shared = cli.with_file_name("app-server-daemon");
    if !shared.is_dir() || root.canonicalize()? != shared.canonicalize()? {
        return Ok(false);
    }
    delegate(&daemon, &installed, version, manual).await
}

pub(crate) async fn delegate(
    daemon: &Daemon,
    installed: &str,
    version: &str,
    manual: bool,
) -> Result<bool> {
    let target = fork_version(version).context("Invalid update version")?;
    let current = installed
        .strip_suffix(TARGET)
        .and_then(|name| name.strip_suffix('-'))
        .and_then(fork_version);
    // The updater has nothing to install when only the CLI is behind.
    if current.is_none_or(|current| current >= target) {
        return Ok(false);
    }
    let settings = daemon.load_settings().await?;
    let request = SharedInstall::request(manual, settings.auto_update_enabled);
    if request.requires_running_daemon_or_updater() {
        let updater = crate::backend::pid_update_loop_backend(daemon.backend_paths(&settings));
        if daemon.running_backend(&settings).await?.is_none()
            && !updater.is_starting_or_running().await?
        {
            return Ok(false);
        }
    }
    if request == SharedInstall::Manual {
        let output = manual_update::request(daemon).await?;
        ensure!(
            output.status != UpdateStatus::Unsupported,
            "{}",
            output.message
        );
    } else if request == SharedInstall::Scheduled
        && let Err(error) = notify(daemon, &settings).await
    {
        // The updater keeps its own schedule. The next terminal check asks again.
        tracing::warn!("Cannot notify the background updater. {error:#}");
    }
    Ok(true)
}

async fn notify(daemon: &Daemon, settings: &DaemonSettings) -> Result<()> {
    let updater = crate::backend::pid_update_loop_backend(daemon.backend_paths(settings));
    if !updater.is_starting_or_running().await? {
        let _operation = daemon.acquire_operation_lock().await?;
        daemon.ensure_managed_updater(settings).await?;
        return Ok(());
    }
    let socket = daemon.manual_update_socket_path();
    let mut connection = codex_uds::UnixStream::connect(&socket).await?;
    connection.write_all(RELEASE_REQUEST).await?;
    Ok(())
}
