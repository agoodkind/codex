//! [ag] Start a second managed server while the first finishes its active turns.

use super::Source;
use super::TARGET;
use super::UpdateLoopControl;
use super::check_selection;
use crate::Daemon;
use crate::RestartIfRunningOutcome;
use crate::backend::PidBackend;
use crate::backend::pid_backend;
use crate::client::UpdateRequest;
use crate::install_lock::InstallLock;
use crate::managed_install::ExecutableIdentity;
use crate::managed_install::executable_identity;
use crate::settings::DaemonSettings;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use std::fs;
use std::path::Path;
use std::time::Duration;
use tokio::signal::unix::Signal;
use tokio::time::timeout;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Routing,
    Restarting,
    Promoted,
}

pub(super) struct Handoff<'a> {
    pub(super) daemon: &'a Daemon,
    pub(super) root: &'a Path,
    pub(super) previous: &'a Path,
    pub(super) stage: &'a Path,
    pub(super) name: &'a str,
    pub(super) identity: ExecutableIdentity,
    pub(super) target: ExecutableIdentity,
    pub(super) settings: DaemonSettings,
    pub(super) source: Source,
}

impl Handoff<'_> {
    async fn check_policy(&self) -> Result<()> {
        check_selection(self.daemon, self.root, self.previous)?;
        crate::update_policy::ensure_allowed(self.daemon).await?;
        ensure!(
            self.daemon.load_settings().await? == self.settings,
            "Daemon settings changed during the handoff"
        );
        Ok(())
    }

    async fn lock_and_verify(
        &self,
        server: &PidBackend,
        candidate: &Path,
    ) -> Result<(tokio::fs::File, InstallLock)> {
        let operation = self.daemon.acquire_operation_lock().await?;
        let install = crate::install_lock::acquire_install_lock(self.root).await?;
        self.check_policy().await?;
        ensure!(
            server.running_executable_identity().await?.as_ref() == Some(&self.identity)
                && executable_identity(&self.previous.join("bin/codex")).await? == self.identity
                && executable_identity(candidate)
                    .await?
                    .same_contents(&self.target),
            "The daemon executables changed during the handoff"
        );
        Ok((operation, install))
    }

    pub(super) async fn run(
        self,
        terminate: &mut Signal,
    ) -> Result<(UpdateLoopControl, Option<RestartIfRunningOutcome>)> {
        let version = self
            .name
            .strip_suffix(&format!("-{TARGET}"))
            .context("Invalid successor release name")?;
        let release = self.root.join("releases").join(self.name);
        let payload = self.stage.join("payload");
        let successor = Daemon {
            socket_path: self.daemon.socket_path.with_file_name("successor.sock"),
            pid_file: self.daemon.pid_file.with_file_name("daemon-successor.pid"),
            managed_codex_bin: release.join("bin/codex"),
            ..self.daemon.clone()
        };
        let server = pid_backend(self.daemon.backend_paths(&self.settings));
        let worker = pid_backend(successor.backend_paths(&self.settings));
        let pid = {
            let existing = self.source.existing_package();
            let candidate = if existing { &release } else { &payload };
            let _locks = self
                .lock_and_verify(&server, &candidate.join("bin/codex"))
                .await?;
            ensure!(
                !worker.is_starting_or_running().await?,
                "A successor daemon already exists"
            );
            // [ag] The CLI already verified the complete package under the installation locks.
            if existing {
                ensure!(
                    release.symlink_metadata()?.is_dir(),
                    "The verified CLI package changed"
                );
            } else {
                ensure!(
                    !release.try_exists()?,
                    "The successor release already exists"
                );
                fs::rename(&payload, &release)?;
            }
            match worker.start_successor(&successor.socket_path).await {
                Ok(pid) => pid,
                Err(error) => {
                    if !existing {
                        fs::rename(&release, &payload)?;
                    }
                    return Err(error).context("Cannot start the successor daemon");
                }
            }
        };

        let mut phase = Phase::Starting;
        let mut stopped = false;
        let update = async {
            successor.wait_until_ready().await?;
            let expected = executable_identity(&successor.managed_codex_bin).await?;
            ensure!(
                expected.same_contents(&self.target)
                    && worker.running_executable_identity().await?.as_ref() == Some(&expected),
                "The successor did not start the verified release"
            );
            self.check_policy().await?;

            // Do not block other clients on a lifecycle lock or impose a deadline on live turns.
            phase = Phase::Routing;
            let handoff = server.wait_for_handoff(&self.daemon.socket_path, version);
            tokio::pin!(handoff);
            let permit = loop {
                tokio::select! {
                    biased;
                    _ = terminate.recv() => {
                        stopped = true;
                        anyhow::bail!("The updater stopped during the handoff");
                    }
                    _ = tokio::signal::ctrl_c(), if matches!(self.source, Source::Cli { .. }) => {
                        stopped = true;
                        anyhow::bail!("The CLI canceled the handoff");
                    }
                    result = &mut handoff => break result?,
                    _ = tokio::time::sleep(Duration::from_secs(5)) => {
                        self.check_policy().await?;
                        ensure!(worker.running_executable_identity().await?.as_ref() == Some(&expected), "The successor exited during the handoff");
                    }
                }
            };
            // The predecessor allows ten seconds to confirm after releasing its last chat.
            let _locks = timeout(Duration::from_secs(8), async {
                let locks = self.lock_and_verify(&server, &successor.managed_codex_bin).await?;
                ensure!(worker.running_executable_identity().await?.as_ref() == Some(&expected), "The successor changed before promotion");
                crate::client::probe(&successor.socket_path).await?;
                anyhow::Ok(locks)
            }).await.context("The updater could not verify the handoff before the confirmation deadline")??;
            phase = Phase::Restarting;
            permit.confirm().await?;
            UpdateRequest::promote(&successor.socket_path, pid).await?;
            phase = Phase::Promoted;
            crate::client::probe(&self.daemon.socket_path).await?;
            ensure!(worker.running_executable_identity().await?.as_ref() == Some(&expected), "The successor exited after promotion");
            fs::rename(&successor.pid_file, &self.daemon.pid_file)?;
            if let Err(error) = super::select(self.root, self.previous, self.stage, self.name) {
                fs::rename(&self.daemon.pid_file, &successor.pid_file)?;
                return Err(error);
            }
            super::selected(self.daemon, self.root, self.name, &self.settings, self.source).await;
            anyhow::Ok(())
        }.await;

        let Err(error) = update else {
            return Ok((
                UpdateLoopControl::Continue,
                Some(RestartIfRunningOutcome::Restarted),
            ));
        };
        let rollback = async {
            if worker.is_starting_or_running().await? {
                if phase == Phase::Starting {
                    worker.stop_with_grace(2).await?;
                } else {
                    // Once routing starts, the successor might own turns even after a lost reply.
                    // Ask it to finish them before restoring the previous selection.
                    let socket = if phase == Phase::Promoted {
                        &self.daemon.socket_path
                    } else {
                        &successor.socket_path
                    };
                    let permit = match worker.wait_for_update(socket).await {
                        Err(error) if phase == Phase::Restarting => {
                            tracing::warn!(%error, "The successor stopped listening on its private socket. Checking the public socket after promotion");
                            worker.wait_for_update(&self.daemon.socket_path).await?
                        }
                        result => result?,
                    };
                    permit.confirm().await?;
                }
            }
            let _operation = self.daemon.acquire_operation_lock().await?;
            let _install = crate::install_lock::acquire_install_lock(self.root).await?;
            check_selection(self.daemon, self.root, self.previous)?;
            if matches!(phase, Phase::Restarting | Phase::Promoted)
                && !server.is_starting_or_running().await? {
                self.daemon
                    .launch_replacement(&self.settings, &self.previous.join("bin/codex"))
                    .await?;
            }
            if !self.source.existing_package() {
                fs::rename(&release, &payload)?;
            }
            anyhow::Ok(())
        }
        .await;
        rollback.with_context(|| {
            format!("Cannot restore the previous daemon after handoff failure: {error:#}")
        })?;
        if stopped {
            return Ok((UpdateLoopControl::Stop, None));
        }
        Err(error).context("Daemon handoff failed. The previous release remains selected")
    }
}
