//! [ag] Fork additions to `pid`.

use super::*;

// [ag] A reused PID must never select a previous writer's unfinished turns.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub async fn recovery_key(pid: u32) -> Result<String> {
    let (zombie, instance) = identity::read_process_details(pid).await?;
    anyhow::ensure!(!zombie, "The daemon has already exited");
    let bytes = serde_json::to_vec(&(pid, instance))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

// [ag] A scheduled update must still own the same server when it confirms the restart.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) struct UpdatePermit<'a> {
    pub(super) backend: &'a PidBackend,
    pub(super) record: PidRecord,
    pub(super) request: crate::client::UpdateRequest,
}

// [ag] A lost control connection does not prove that the successor released its writers.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub struct SuccessorProcess {
    pub(super) pid: u32,
    pub(super) identity: identity::ProcessIdentity,
}

impl UpdatePermit<'_> {
    pub(crate) async fn confirm(self) -> Result<()> {
        let Self {
            backend,
            record,
            request,
        } = self;
        anyhow::ensure!(
            backend.wait_for_pid_start().await?.as_ref() == Some(&record)
                && backend.record_is_active(&record).await?,
            "The managed daemon changed during the update"
        );
        request.confirm().await?;
        // Once the daemon commits to shutdown, it must finish saving threads
        // before the updater can start its replacement.
        while backend.record_is_active(&record).await? {
            if let Ok(pid) = libc::pid_t::try_from(record.pid)
                && pid > 0
            {
                unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
            }
            sleep(STOP_POLL_INTERVAL).await;
        }
        Ok(())
    }
}

impl PidBackend {
    // [ag] Each request must address the process that owns the PID file.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(super) async fn active_record(&self) -> Result<PidRecord> {
        let record = self
            .wait_for_pid_start()
            .await?
            .context("The daemon exited before the update")?;
        anyhow::ensure!(
            self.record_is_active(&record).await?,
            "The daemon exited before the update"
        );
        Ok(record)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) async fn active_pid(&self) -> Result<u32> {
        Ok(self.active_record().await?.pid)
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) async fn prepare_update(
        &self,
        socket_path: &Path,
    ) -> Result<Option<UpdatePermit<'_>>> {
        let record = self.active_record().await?;
        let request = crate::client::UpdateRequest::prepare(socket_path, record.pid).await?;
        Ok(request.map(|request| UpdatePermit {
            backend: self,
            record,
            request,
        }))
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) async fn wait_for_handoff(
        &self,
        socket_path: &Path,
        version: &str,
    ) -> Result<UpdatePermit<'_>> {
        let record = self.active_record().await?;
        let request =
            crate::client::UpdateRequest::handoff(socket_path, record.pid, version).await?;
        Ok(UpdatePermit {
            backend: self,
            record,
            request,
        })
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) async fn wait_for_update(&self, socket_path: &Path) -> Result<UpdatePermit<'_>> {
        let record = self.active_record().await?;
        let request = crate::client::wait_for_update(socket_path, record.pid).await?;
        Ok(UpdatePermit {
            backend: self,
            record,
            request,
        })
    }

    // [ag] Never follow a replacement PID file when retiring a verified writer.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) async fn retire_writer(&self, expected: u32) -> Result<()> {
        let PidFileState::Running(record) = self.read_pid_file_state().await? else {
            anyhow::ensure!(
                !self.is_starting_or_running().await?,
                "Daemon ownership changed during cutover"
            );
            return Ok(());
        };
        anyhow::ensure!(
            record.pid == expected,
            "The public daemon changed during cutover"
        );
        if self.record_is_active(&record).await? {
            self.force_terminate_process(expected)?;
        }
        tokio::time::timeout(STOP_FORCE_TIMEOUT, async {
            while self.record_is_active(&record).await? {
                sleep(STOP_POLL_INTERVAL).await;
            }
            anyhow::Ok(())
        })
        .await
        .context("The retiring daemon did not exit")??;
        anyhow::ensure!(
            matches!(
                self.refresh_after_stale_record(&record).await?,
                PidFileState::Missing
            ),
            "Another daemon claimed the public socket"
        );
        Ok(())
    }
}

impl SuccessorProcess {
    pub async fn capture(socket: &codex_uds::UnixStream) -> Result<Self> {
        socket.ensure_same_user()?;
        let pid = socket.peer_pid()?;
        let (zombie, identity) = identity::read_process_details(pid).await?;
        anyhow::ensure!(!zombie, "The successor exited before migration");
        Ok(Self { pid, identity })
    }

    pub async fn running(&self) -> Result<bool> {
        if !process_exists(self.pid) {
            return Ok(false);
        }
        match self.identity.matches_process(self.pid).await {
            Ok((zombie, same)) => Ok(same && !zombie),
            Err(_) if !process_exists(self.pid) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn stop_if_idle(&self, path: &Path) -> Result<bool> {
        if !self.running().await? {
            return Ok(false);
        }
        crate::client::request_idle_shutdown(path, self.pid).await
    }
}
