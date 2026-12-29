//! [ag] Coordinate a live daemon update without retiring the only writer.

#[path = "handoff_journal.rs"]
mod journal;
#[path = "offline.rs"]
mod offline;

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
#[path = "offline_live_tests.rs"]
mod offline_live_tests;

use journal::Journal;
pub(crate) use journal::diagnostics;
pub(crate) use journal::pending;
pub use journal::recovery_source;
pub(crate) use journal::replacement;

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
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::Instant;
use tokio::time::timeout;
use tokio::time::timeout_at;

// Reserve time to close active terminals and verify that the old writer exited.
const RETIRE: Duration = Duration::from_millis(900);
const FORCE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    Starting,
    Routing,
    Restarting,
    Promoted,
    Reverting,
    Reverted,
}

#[derive(Debug, PartialEq, Eq)]
enum Recovery {
    RetryForward,
    ResumePromotion,
    Rollback,
}

impl Phase {
    fn recovery(self, live: bool, canceled: bool, attempts: u64) -> Recovery {
        if !live || matches!(self, Self::Starting | Self::Reverting | Self::Reverted) {
            return Recovery::Rollback;
        }
        if !canceled && attempts < 2 {
            return Recovery::RetryForward;
        }
        match self {
            // A lost promotion reply does not authorize draining the new public server.
            Self::Promoted | Self::Restarting => Recovery::ResumePromotion,
            _ => Recovery::Rollback,
        }
    }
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

// [ag] Reuse a digest only within one attempt. Check the file and process again
// after every acknowledgment, including when the updater still owns both locks.
#[derive(PartialEq, Eq)]
struct FileStamp {
    path: PathBuf,
    #[cfg(unix)]
    device: u64,
    #[cfg(unix)]
    inode: u64,
    size: u64,
    #[cfg(unix)]
    modified: (i64, i64),
    #[cfg(unix)]
    changed: (i64, i64),
    #[cfg(not(unix))]
    modified: Option<std::time::SystemTime>,
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

impl FileStamp {
    async fn read(path: &Path) -> Result<Self> {
        let path = tokio::fs::canonicalize(path).await?;
        let file = tokio::fs::metadata(&path).await?;
        Ok(Self {
            path,
            #[cfg(unix)]
            device: file.dev(),
            #[cfg(unix)]
            inode: file.ino(),
            size: file.len(),
            #[cfg(unix)]
            modified: (file.mtime(), file.mtime_nsec()),
            #[cfg(unix)]
            changed: (file.ctime(), file.ctime_nsec()),
            #[cfg(not(unix))]
            modified: file.modified().ok(),
            #[cfg(not(unix))]
            created: file.created().ok(),
        })
    }
}

struct VerifiedExecutable {
    identity: ExecutableIdentity,
    stamp: FileStamp,
}

impl VerifiedExecutable {
    async fn read(path: &Path, target: &ExecutableIdentity) -> Result<Self> {
        let stamp = FileStamp::read(path).await?;
        let identity = executable_identity(&stamp.path).await?;
        ensure!(
            identity.same_contents(target) && FileStamp::read(path).await? == stamp,
            "The executable changed during verification"
        );
        Ok(Self { identity, stamp })
    }

    async fn check_file(&self, path: &Path) -> Result<()> {
        ensure!(
            FileStamp::read(path).await? == self.stamp,
            "The verified executable changed"
        );
        Ok(())
    }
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
    ) -> Result<((tokio::fs::File, InstallLock), VerifiedExecutable)> {
        let operation = self.daemon.acquire_operation_lock().await?;
        let install = crate::install_lock::acquire_install_lock(self.root).await?;
        self.check_policy().await?;
        ensure!(
            server.running_executable_identity().await?.as_ref() == Some(&self.identity)
                && executable_identity(&self.previous.join(crate::fork_release::ENTRYPOINT))
                    .await?
                    == self.identity,
            "The daemon executables changed during the handoff"
        );
        let verified = VerifiedExecutable::read(candidate, &self.target).await?;
        Ok(((operation, install), verified))
    }

    fn successor(&self) -> Daemon {
        Daemon {
            socket_path: self.daemon.socket_path.with_file_name("successor.sock"),
            pid_file: self.daemon.pid_file.with_file_name("daemon-successor.pid"),
            managed_codex_bin: self
                .root
                .join("releases")
                .join(self.name)
                .join(crate::fork_release::ENTRYPOINT),
            ..self.daemon.clone()
        }
    }

    pub(super) async fn run(
        self,
        cancellation: impl Future<Output = Option<()>>,
    ) -> Result<(UpdateLoopControl, Option<RestartIfRunningOutcome>)> {
        let release = self.root.join("releases").join(self.name);
        let payload = self.stage.join("payload");
        let successor = self.successor();
        let server = pid_backend(self.daemon.backend_paths(&self.settings));
        let worker = pid_backend(successor.backend_paths(&self.settings));
        let mut journal = Journal::new(&self, server.active_pid().await?)?;
        {
            let existing = self.source.existing_package();
            let candidate = if existing { &release } else { &payload };
            let _locks = self
                .lock_and_verify(&server, &candidate.join(crate::fork_release::ENTRYPOINT))
                .await?;
            ensure!(
                !pending(self.daemon)? && !worker.is_starting_or_running().await?,
                "Another handoff needs recovery before a new update can start"
            );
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
            }
            journal.persist(self.daemon)?;
            if !existing {
                fs::rename(&payload, &release)?;
            }
            #[cfg(target_os = "macos")]
            if let Err(error) = crate::fork_release::stable::publish(self.root, &release) {
                if !existing {
                    fs::rename(&release, &payload)?;
                }
                journal.finish(self.daemon, "launch_failed")?;
                return Err(error);
            }
            match worker.start_successor(&successor.socket_path).await {
                Ok(pid) => {
                    journal.successor_pid = pid;
                    journal.advance(self.daemon, Phase::Starting)?;
                }
                Err(error) => {
                    journal.failure(self.daemon, "start_successor", &error)?;
                    #[cfg(target_os = "macos")]
                    crate::fork_release::stable::restore(self.root, &release, self.previous)?;
                    if !existing {
                        fs::rename(&release, &payload)?;
                    }
                    journal.finish(self.daemon, "launch_failed")?;
                    return Err(error).context("Cannot start the successor daemon");
                }
            }
        }
        self.drive(cancellation, journal).await
    }

    async fn verify_worker(
        &self,
        worker: &PidBackend,
        journal: &Journal,
    ) -> Result<VerifiedExecutable> {
        let verified =
            VerifiedExecutable::read(&self.successor().managed_codex_bin, &self.target).await?;
        self.check_worker(worker, journal, &verified).await?;
        Ok(verified)
    }

    async fn check_worker(
        &self,
        worker: &PidBackend,
        journal: &Journal,
        verified: &VerifiedExecutable,
    ) -> Result<()> {
        verified
            .check_file(&self.successor().managed_codex_bin)
            .await?;
        ensure!(
            worker.running_executable_identity().await?.as_ref() == Some(&verified.identity)
                && (journal.successor_pid == 0
                    || worker.active_pid().await? == journal.successor_pid),
            "The successor changed during the handoff"
        );
        Ok(())
    }

    async fn drive(
        &self,
        cancellation: impl Future<Output = Option<()>>,
        mut journal: Journal,
    ) -> Result<(UpdateLoopControl, Option<RestartIfRunningOutcome>)> {
        tokio::pin!(cancellation);
        let successor = self.successor();
        let server = pid_backend(self.daemon.backend_paths(&self.settings));
        let worker = pid_backend(successor.backend_paths(&self.settings));
        let mut stopped = false;
        let mut operation = "start_successor";
        let mut attempts = 0;
        let (error, recovery) = loop {
            let update = async {
                let starting = journal.phase == Phase::Starting;
                if starting {
                    operation = "successor_readiness";
                    successor.wait_until_ready().await?;
                }
                if matches!(journal.phase, Phase::Reverted | Phase::Reverting) {
                    operation = "resume_rollback";
                    anyhow::bail!("Resuming an interrupted rollback");
                }
                operation = "verify_successor";
                let expected = self.verify_worker(&worker, &journal).await?;
                if starting {
                    journal.successor_pid = worker.active_pid().await?;
                    operation = "check_policy";
                    self.check_policy().await?;
                    operation = "negotiate_recovery";
                    ensure!(
                        UpdateRequest::transfer_query(&successor.socket_path, "identity").await?
                            == journal.successor_pid.to_string(),
                        "The recovery socket does not match the managed daemon"
                    );
                    journal.offline_key = offline::negotiate(&successor.socket_path, journal.source_pid).await?;
                    journal.recoverable = journal.offline_key.is_some();
                    journal.advance(self.daemon, Phase::Routing)?;
                }
                if journal.phase == Phase::Routing && journal.recoverable
                    && !server.is_starting_or_running().await? {
                    // The original process exited before the confirmation arrived.
                    // Its remaining persistent chats can reopen on the verified successor.
                    operation = "verify_surviving_owner";
                    self.check_worker(&worker, &journal, &expected).await?;
                    journal.advance(self.daemon, Phase::Restarting)?;
                }
                if journal.phase == Phase::Routing {
                    operation = "verify_predecessor";
                    let previous_path = self.previous.join(crate::fork_release::ENTRYPOINT);
                    let previous = VerifiedExecutable::read(&previous_path, &self.identity).await?;
                    let same_path = previous.identity == self.identity;
                    #[cfg(target_os = "macos")]
                    let same_path = same_path || crate::fork_release::stable::retired(self.previous, &self.identity)?;
                    ensure!(same_path
                        && server.active_pid().await? == journal.source_pid
                        && server.running_executable_identity().await?.as_ref() == Some(&self.identity),
                        "The previous daemon changed during the handoff");
                    operation = "check_policy";
                    self.check_policy().await?;
                    operation = "verify_successor";
                    self.check_worker(&worker, &journal, &expected).await?;
                    let _operation_lock = self.daemon.acquire_operation_lock().await?;
                    let _install_lock = crate::install_lock::acquire_install_lock(self.root).await?;
                    self.check_policy().await?;
                    previous.check_file(&previous_path).await?;
                    self.check_worker(&worker, &journal, &expected).await?;
                    let now = journal::timestamp();
                    journal.cutover_started_ms.get_or_insert(now);
                    journal.persist(self.daemon)?;
                    journal.record("cutover_started");
                    operation = "verify_before_promotion";
                    tokio::select! {
                        biased;
                        _ = &mut cancellation => {
                            stopped = true;
                            operation = "updater_terminated";
                            anyhow::bail!("The updater stopped during the handoff");
                        }
                        _ = tokio::signal::ctrl_c(), if matches!(self.source, Source::Cli { .. }) => {
                            stopped = true;
                            operation = "cli_interrupted";
                            anyhow::bail!("The CLI canceled the handoff");
                        }
                        verified = timeout(Duration::from_millis(400), async {
                            self.check_policy().await?;
                            crate::client::probe(&successor.socket_path).await?;
                            ensure!(server.active_pid().await? == journal.source_pid
                                && server.running_executable_identity().await?.as_ref() == Some(&self.identity),
                                "The previous daemon changed before promotion");
                            if let Some(key) = &journal.offline_key {
                                ensure!(&crate::recovery_key(journal.source_pid).await? == key,
                                    "The original writer changed during the update");
                            }
                            previous.check_file(&previous_path).await?;
                            self.check_worker(&worker, &journal, &expected).await
                        }) => {
                            verified.context("The updater could not verify both daemons before promotion")??;
                        }
                    }
                    journal.forced = true;
                    if journal.offline_key.is_some() {
                        journal.writer_ids =
                            offline::candidates(self.daemon, Instant::now() + Duration::from_secs(2)).await;
                    }
                    operation = "synchronize_environment";
                    let _mirror = offline::mirror_environment(&self.daemon.socket_path, journal.source_pid).await?;
                    journal.advance(self.daemon, Phase::Restarting)?;
                    operation = "retire_writer";
                    journal.persist(self.daemon)?;
                    journal.record("retiring");
                    let retire = format!("retire:{}-{}", journal.source_pid, journal.successor_pid);
                    let retire_by = Instant::now() + (RETIRE - FORCE);
                    if !matches!(timeout_at(retire_by, UpdateRequest::transfer_query(&self.daemon.socket_path, &retire)).await, Ok(Ok(reply)) if reply == "retired") {
                        journal.record("retire_unacknowledged");
                    }
                    self.check_worker(&worker, &journal, &expected).await?;
                    server.retire_writer(journal.source_pid).await?;
                    journal.source_exited_ms = Some(journal::timestamp());
                    journal.persist(self.daemon)?;
                    journal.record("source_exited");
                    operation = "promote_successor";
                    self.promote(&mut journal, &worker, &expected).await?;
                } else {
                    let _operation = self.daemon.acquire_operation_lock().await?;
                    let _install = crate::install_lock::acquire_install_lock(self.root).await?;
                    operation = "reconcile_promotion";
                    if journal.phase == Phase::Restarting && server.is_starting_or_running().await? {
                        ensure!(server.active_pid().await? == journal.source_pid,
                            "Another daemon claimed the public socket");
                        journal.advance(self.daemon, Phase::Routing)?;
                        anyhow::bail!("The previous daemon still owns the public socket");
                    }
                    check_selection(self.daemon, self.root, self.previous)?;
                    self.promote(&mut journal, &worker, &expected).await?;
                }
                anyhow::Ok(())
            }.await;
            match update {
                Ok(()) => {
                    journal.finish(self.daemon, "completed")?;
                    super::selected(
                        self.daemon,
                        self.root,
                        self.name,
                        &self.settings,
                        self.source,
                    )
                    .await;
                    return Ok((
                        UpdateLoopControl::Continue,
                        Some(RestartIfRunningOutcome::Restarted),
                    ));
                }
                Err(error) => {
                    journal.failure(self.daemon, operation, &error)?;
                    let recovery = journal.phase.recovery(
                        journal.recoverable,
                        stopped || operation == "check_policy",
                        attempts,
                    );
                    if recovery != Recovery::RetryForward {
                        break (error, recovery);
                    }
                    attempts += 1;
                    journal.record("retry_forward");
                    tokio::time::sleep(Duration::from_millis(250 * attempts)).await;
                }
            }
        };
        // Never retire a successor with committed work, even when a promotion reply
        // is lost. A new updater can finish publishing the same process.
        if recovery == Recovery::ResumePromotion && worker.is_starting_or_running().await? {
            journal.record("pending_promotion");
            return Err(error).context("The successor is running. Retry promotion.");
        }
        if let Err(rollback) = self.rollback(&mut journal, &server, &worker).await {
            journal.failure(self.daemon, "rollback", &rollback)?;
            return Err(rollback).with_context(|| {
                format!("Cannot restore the previous daemon after handoff failure: {error:#}")
            });
        }
        if stopped {
            return Ok((UpdateLoopControl::Stop, None));
        }
        Err(error).context("Daemon handoff failed. The previous release remains selected")
    }

    async fn promote(
        &self,
        journal: &mut Journal,
        worker: &PidBackend,
        verified: &VerifiedExecutable,
    ) -> Result<()> {
        let successor = self.successor();
        self.check_worker(worker, journal, verified).await?;
        if journal.phase == Phase::Restarting {
            // The successor can accept promotion before its acknowledgment arrives.
            // Only retry a command on the private socket if it still exists.
            if crate::client::probe(&self.daemon.socket_path)
                .await
                .is_err()
            {
                // The original process may have exited just before its updater crashed.
                if journal.source_exited_ms.is_none() {
                    journal.source_exited_ms = Some(journal::timestamp());
                    journal.persist(self.daemon)?;
                }
                if let Ok(reply) =
                    UpdateRequest::transfer_query(&successor.socket_path, "counts").await
                    && let Ok((transferred, interrupted)) =
                        serde_json::from_str::<(usize, Option<usize>)>(&reply)
                {
                    journal.transferred = Some(transferred);
                    journal.interrupted = interrupted;
                    journal.persist(self.daemon)?;
                }
                UpdateRequest::promote(&successor.socket_path, journal.successor_pid).await?;
            }
            journal.advance(self.daemon, Phase::Promoted)?;
        }
        crate::client::probe(&self.daemon.socket_path).await?;
        ensure!(
            crate::client::probe(&successor.socket_path).await.is_err()
                && (!journal.recoverable
                    || UpdateRequest::transfer_query(&self.daemon.socket_path, "identity").await?
                        == journal.successor_pid.to_string()),
            "The successor did not take ownership of the public socket"
        );
        self.check_worker(worker, journal, verified).await?;
        fs::rename(&successor.pid_file, &self.daemon.pid_file)?;
        // A failed selection may leave staged symlinks. Use a fresh directory for each attempt.
        if let Err(error) = self.select() {
            fs::rename(&self.daemon.pid_file, &successor.pid_file)?;
            return Err(error);
        }
        Ok(())
    }

    fn select(&self) -> Result<()> {
        let stage = tempfile::tempdir_in(self.root)?;
        super::select(self.root, self.previous, stage.path(), self.name)
    }

    async fn rollback(
        &self,
        journal: &mut Journal,
        server: &PidBackend,
        worker: &PidBackend,
    ) -> Result<()> {
        let successor = self.successor();
        if worker.is_starting_or_running().await? {
            self.verify_worker(worker, journal).await?;
            worker.stop_with_grace(2).await?;
        }
        let _operation = self.daemon.acquire_operation_lock().await?;
        let _install = crate::install_lock::acquire_install_lock(self.root).await?;
        check_selection(self.daemon, self.root, self.previous)?;
        #[cfg(target_os = "macos")]
        crate::fork_release::stable::restore(
            self.root,
            &self.root.join("releases").join(self.name),
            self.previous,
        )?;
        if !server.is_starting_or_running().await? {
            self.daemon
                .launch_replacement(
                    &self.settings,
                    &self.previous.join(crate::fork_release::ENTRYPOINT),
                )
                .await?;
        }
        let release = self.root.join("releases").join(self.name);
        if !self.source.existing_package() && release.try_exists()? {
            ensure!(
                !worker.is_starting_or_running().await?
                    && server.running_executable_identity().await?.as_ref() == Some(&self.identity)
                    && executable_identity(&successor.managed_codex_bin)
                        .await?
                        .same_contents(&self.target),
                "The daemon changed before retiring the failed release"
            );
            fs::rename(&release, self.stage.join("payload"))?;
        }
        journal.finish(self.daemon, "restored")
    }
}

// [ag] A returning updater acquires the update reservation before reading this record.
// Validate package names and executable identities before reusing a detached process.
pub(crate) async fn recover(
    daemon: &Daemon,
    root: &Path,
    terminate: impl std::future::Future<Output = Option<()>>,
) -> Result<bool> {
    let Some(journal) = Journal::read(daemon)? else {
        return Ok(false);
    };
    journal.record("recover");
    ensure!(
        super::supports_handoff(&journal.original) && super::supports_handoff(&journal.release),
        "Unexpected release name in the interrupted daemon update"
    );
    let releases = root.join("releases").canonicalize()?;
    let previous = releases.join(&journal.original);
    let release = releases.join(&journal.release);
    let current = root.join("current").canonicalize()?;
    ensure!(
        current == previous || current == release,
        "The daemon selection changed during recovery"
    );
    let stage = tempfile::tempdir_in(root)?;
    let name = journal.release.clone();
    let plan = Handoff {
        daemon,
        root,
        previous: &previous,
        stage: stage.path(),
        name: &name,
        identity: journal.identity.clone(),
        target: journal.target.clone(),
        settings: journal.settings.clone(),
        source: journal.source,
    };
    let server = pid_backend(daemon.backend_paths(&plan.settings));
    let successor = plan.successor();
    let worker = pid_backend(successor.backend_paths(&plan.settings));
    if journal.phase == Phase::Promoted
        && !worker.is_starting_or_running().await?
        && server.is_starting_or_running().await?
    {
        let _operation = daemon.acquire_operation_lock().await?;
        let _install = crate::install_lock::acquire_install_lock(root).await?;
        // The updater exited after the PID rename but before recording completion.
        plan.verify_worker(&server, &journal).await?;
        crate::client::probe(&daemon.socket_path).await?;
        ensure!(
            root.join("current").canonicalize()? == current,
            "The selected release changed during recovery"
        );
        if current == previous {
            plan.select()?;
        } else if fs::read_to_string(root.join("auto-update-version"))? != name {
            fs::write(stage.path().join("auto-update-version"), &name)?;
            fs::rename(
                stage.path().join("auto-update-version"),
                root.join("auto-update-version"),
            )?;
        }
        journal.finish(daemon, "reconciled")?;
        super::selected(daemon, root, &name, &plan.settings, plan.source).await;
        return Ok(true);
    }
    ensure!(
        current == previous,
        "The selected release no longer matches the interrupted update"
    );
    let (control, _) = plan.drive(terminate, journal).await?;
    ensure!(
        matches!(control, UpdateLoopControl::Continue),
        "Interrupted daemon recovery"
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::Phase;
    use super::Recovery;
    use super::VerifiedExecutable;
    use super::executable_identity;
    use pretty_assertions::assert_eq;
    use std::fs;

    #[tokio::test]
    async fn ag_handoff_rechecks_a_replaced_executable_before_reusing_its_digest()
    -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let binary = home.path().join("codex");
        let other = home.path().join("replacement");
        fs::write(&binary, b"first")?;
        let target = executable_identity(&binary).await?;
        let verified = VerifiedExecutable::read(&binary, &target).await?;
        verified.check_file(&binary).await?;
        fs::write(&other, b"other")?;
        fs::rename(&other, &binary)?;
        assert!(verified.check_file(&binary).await.is_err());
        assert!(VerifiedExecutable::read(&binary, &target).await.is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ag_handoff_rejects_a_retargeted_previous_path_before_confirmation()
    -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let original = home.path().join("previous");
        let replacement = home.path().join("replacement");
        let installed = home.path().join("installed");
        fs::write(&installed, b"same")?;
        fs::hard_link(&installed, &replacement)?;
        std::os::unix::fs::symlink(&installed, &original)?;
        let identity = executable_identity(&original).await?;
        let checked = VerifiedExecutable::read(&original, &identity).await?;
        checked.check_file(&original).await?;
        std::fs::remove_file(&original)?;
        std::os::unix::fs::symlink(&replacement, &original)?;
        assert!(
            executable_identity(&original)
                .await?
                .same_contents(&identity)
        );
        assert!(checked.check_file(&original).await.is_err());
        Ok(())
    }

    #[test]
    fn ag_failed_promotion_keeps_the_successor_available_after_retries() {
        for phase in [Phase::Restarting, Phase::Promoted] {
            assert_eq!(phase.recovery(true, false, 0), Recovery::RetryForward);
            assert_eq!(phase.recovery(true, false, 2), Recovery::ResumePromotion);
            assert_eq!(phase.recovery(true, true, 0), Recovery::ResumePromotion);
        }
    }

    #[test]
    fn ag_partial_handoff_retries_before_reversing_without_restart_loops() {
        assert_eq!(
            Phase::Routing.recovery(true, false, 0),
            Recovery::RetryForward
        );
        assert_eq!(Phase::Routing.recovery(true, false, 2), Recovery::Rollback);
        assert_eq!(Phase::Routing.recovery(true, true, 0), Recovery::Rollback);
        assert_eq!(Phase::Routing.recovery(false, false, 0), Recovery::Rollback);
        for phase in [Phase::Starting, Phase::Reverting, Phase::Reverted] {
            assert_eq!(phase.recovery(true, false, 0), Recovery::Rollback);
        }
    }
}
