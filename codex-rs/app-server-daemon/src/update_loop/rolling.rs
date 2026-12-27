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
pub use journal::pull_recovery_enabled;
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
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::signal::unix::Signal;
use tokio::time::Instant;
use tokio::time::timeout;
use tokio::time::timeout_at;

const CUTOVER: Duration = Duration::from_secs(5);
// Reserve time to close active terminals and verify that the old writer exited.
const RETIRE: Duration = Duration::from_millis(900);
const FORCE: Duration = Duration::from_millis(300);

fn remaining(started: u64, now: u64) -> Duration {
    CUTOVER.saturating_sub(Duration::from_millis(now.saturating_sub(started)))
}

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
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl FileStamp {
    async fn read(path: &Path) -> Result<Self> {
        let path = tokio::fs::canonicalize(path).await?;
        let file = tokio::fs::metadata(&path).await?;
        Ok(Self {
            path,
            device: file.dev(),
            inode: file.ino(),
            size: file.len(),
            modified: (file.mtime(), file.mtime_nsec()),
            changed: (file.ctime(), file.ctime_nsec()),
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
                && executable_identity(&self.previous.join("bin/codex")).await? == self.identity,
            "The daemon executables changed during the handoff"
        );
        let verified = VerifiedExecutable::read(candidate, &self.target).await?;
        Ok(((operation, install), verified))
    }

    fn successor(&self) -> Daemon {
        Daemon {
            socket_path: self.daemon.socket_path.with_file_name("successor.sock"),
            pid_file: self.daemon.pid_file.with_file_name("daemon-successor.pid"),
            managed_codex_bin: self.root.join("releases").join(self.name).join("bin/codex"),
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
                .lock_and_verify(&server, &candidate.join("bin/codex"))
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
        let version = self
            .name
            .strip_suffix(&format!("-{TARGET}"))
            .context("Invalid successor release name")?;
        let successor = self.successor();
        let server = pid_backend(self.daemon.backend_paths(&self.settings));
        let worker = pid_backend(successor.backend_paths(&self.settings));
        let mut stopped = false;
        let mut operation = "start_successor";
        let mut attempts = 0;
        let mut deadline = None;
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
                    // Older servers can reject a new transfer command by closing the socket.
                    operation = "negotiate_recovery";
                    let live = supports_recovery(&successor.socket_path, journal.successor_pid).await?;
                    if live {
                        journal.offline_key = offline::negotiate(&successor.socket_path, journal.source_pid).await?;
                    }
                    journal.recoverable = live && (journal.offline_key.is_some()
                        || supports_recovery(&self.daemon.socket_path, journal.source_pid).await?);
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
                    // [ag] Hash both executables before asking the server to start its confirmation timer.
                    let previous_path = self.previous.join("bin/codex");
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
                    let offline = journal.offline_key.is_some();
                    let mut protect_turns = !offline && journal.recoverable
                        && UpdateRequest::transfer_query(&successor.socket_path, "fallback").await? == "fallback/v1"
                        && UpdateRequest::transfer_query(&self.daemon.socket_path, "fallback").await? == "fallback/v1";
                    let now = journal::timestamp();
                    let started = *journal.cutover_started_ms.get_or_insert(now);
                    let end = *deadline.get_or_insert_with(|| Instant::now() + remaining(started, now));
                    journal.persist(self.daemon)?;
                    journal.record("cutover_started");
                    operation = "transfer_chats";
                    let handoff = server.wait_for_handoff(&self.daemon.socket_path, version);
                    tokio::pin!(handoff);
                    // Keep the control socket open until exit. Dropping it tells the
                    // original server to take back conversations during rollback.
                    let permit = tokio::select! {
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
                        // Older writers can supply a final live list, but never wait for
                        // capability detection beyond the normal handoff window.
                        () = async {
                            protect_turns = offline::legacy_writer(&self.daemon.socket_path).await;
                            std::future::pending::<()>().await;
                        }, if offline => unreachable!(),
                        result = offline::request(end - RETIRE, offline, &mut handoff) => result?,
                    };
                    operation = "verify_before_promotion";
                    timeout(Duration::from_millis(400), async {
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
                    }).await.context("The updater could not verify both daemons before promotion")??;
                    journal.forced = permit.is_none();
                    // [ag] Older replacements still require confirmation over the live socket.
                    if journal.forced && protect_turns {
                        operation = "protect_active_turns";
                        let request = format!("protect:{}-{}", journal.source_pid, journal.successor_pid);
                        let reply = timeout_at(end - FORCE, UpdateRequest::transfer_query(&self.daemon.socket_path, &request))
                            .await.context("Timed out confirming active turns before retirement")??;
                        ensure!(reply == "protected", "The successor did not confirm active turns");
                    }
                    if journal.forced && offline {
                        journal.writer_ids = offline::candidates(self.daemon, end - FORCE).await;
                    }
                    journal.advance(self.daemon, Phase::Restarting)?;
                    operation = "confirm_release";
                    if let Some(permit) = permit {
                        journal.forced = offline::request(end - FORCE, offline, permit.confirm()).await?.is_none();
                    }
                    if journal.forced {
                        operation = "retire_writer";
                        journal.persist(self.daemon)?;
                        journal.record("retiring");
                        let retire = format!("retire:{}-{}", journal.source_pid, journal.successor_pid);
                        // An early transport failure must not spend another full socket timeout.
                        let retire_by = (end - FORCE).min(Instant::now() + (RETIRE - FORCE));
                        if !matches!(timeout_at(retire_by, UpdateRequest::transfer_query(&self.daemon.socket_path, &retire)).await, Ok(Ok(reply)) if reply == "retired") {
                            journal.record("retire_unacknowledged");
                        }
                        self.check_worker(&worker, &journal, &expected).await?;
                        server.retire_writer(journal.source_pid).await?;
                    }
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
            if journal.phase == Phase::Starting {
                worker.stop_with_grace(2).await?;
            } else {
                if journal.recoverable && journal.phase != Phase::Reverted {
                    journal.advance(self.daemon, Phase::Reverting)?;
                    loop {
                        ensure!(
                            server.active_pid().await? == journal.source_pid,
                            "The original daemon changed during rollback"
                        );
                        if UpdateRequest::revert(&self.daemon.socket_path).await? {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                    journal.advance(self.daemon, Phase::Reverted)?;
                    self.verify_worker(worker, journal).await?;
                }
                // A live/v2 successor releases every conversation before shutdown.
                // Earlier versions still require the compatibility drain.
                let socket = if journal.phase == Phase::Promoted {
                    &self.daemon.socket_path
                } else {
                    &successor.socket_path
                };
                let permit = match worker.wait_for_update(socket).await {
                    Err(error) if journal.phase == Phase::Restarting => {
                        tracing::warn!(%error, "Checking the public socket after promotion");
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
        #[cfg(target_os = "macos")]
        crate::fork_release::stable::restore(
            self.root,
            &self.root.join("releases").join(self.name),
            self.previous,
        )?;
        if !server.is_starting_or_running().await? {
            self.daemon
                .launch_replacement(&self.settings, &self.previous.join("bin/codex"))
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

async fn supports_recovery(socket: &Path, pid: u32) -> Result<bool> {
    use tokio_tungstenite::tungstenite::Error;
    use tokio_tungstenite::tungstenite::error::ProtocolError;

    match UpdateRequest::transfer_query(socket, "recovery").await {
        Ok(reply) if reply == "live/v2" => {
            ensure!(
                UpdateRequest::transfer_query(socket, "identity").await? == pid.to_string(),
                "The recovery socket does not match the managed daemon"
            );
            Ok(true)
        }
        Ok(reply) if reply == "failed" => Ok(false),
        Ok(_) => anyhow::bail!("Unexpected recovery protocol version"),
        // Older public daemons close the socket without replying to unsupported commands.
        Err(error)
            if matches!(
                error.downcast_ref::<Error>(),
                Some(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake))
            ) =>
        {
            crate::diagnostics::event("legacy_handoff", serde_json::json!({"pid": pid}));
            Ok(false)
        }
        Err(error) => Err(error).context("Unable to verify the recovery protocol"),
    }
}

// [ag] A returning updater acquires the update reservation before reading this record.
// Validate package names and executable identities before reusing a detached process.
pub(crate) async fn recover(daemon: &Daemon, root: &Path, terminate: &mut Signal) -> Result<bool> {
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
    let (control, _) = plan.drive(terminate.recv(), journal).await?;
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

    #[test]
    fn ag_restarting_the_updater_never_renews_the_cutover_deadline() {
        use std::time::Duration;
        assert_eq!(super::remaining(100, 100), Duration::from_secs(5));
        assert_eq!(super::remaining(100, 4100), Duration::from_secs(1));
        assert_eq!(super::remaining(100, 5100), Duration::ZERO);
        assert_eq!(super::remaining(100, 9100), Duration::ZERO);
    }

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
