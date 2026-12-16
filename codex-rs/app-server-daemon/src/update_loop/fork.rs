// [ag] Recheck the selected daemon and update policy before switching releases.
//! Install verified fork releases in the daemon's own package directory.

use super::UpdateLoopControl;
use super::UpdateTrigger;
use super::check::Operation;
use super::selected_release;
use crate::Daemon;
use crate::RestartIfRunningOutcome;
use crate::fork_release;
use crate::fork_release::Manifest;
use crate::fork_release::RELEASES;
use crate::managed_install::executable_identity;
use crate::managed_install::release_version;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use codex_app_server_transport::daemon_recovery;
use std::fs;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use tokio::signal::unix::Signal;

const TARGET: &str = "aarch64-apple-darwin";

// [ag] Only busy servers need a second process during an update.
#[path = "rolling.rs"]
mod rolling;

pub(crate) use rolling::diagnostics;
pub(crate) use rolling::pending;
pub(crate) use rolling::recover;
#[cfg(target_os = "macos")]
pub(crate) use rolling::replacement;

// [ag] Exclude competing updates across CLI and updater processes without
// blocking ordinary daemon operations while a turn finishes.
pub(crate) fn claim_update(root: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join("fork-update.lock"))?;
    file.try_lock()
        .context("Cannot reserve the daemon update. Retry after the current update finishes.")?;
    Ok(file)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Source {
    Scheduled,
    Manual,
    Cli { existing: bool },
}

impl Source {
    fn enabled(self, auto_update_enabled: bool) -> bool {
        self != Self::Scheduled || auto_update_enabled
    }

    fn existing_package(self) -> bool {
        matches!(self, Self::Cli { existing: true })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Manual => "manual",
            Self::Cli { .. } => "from-cli",
        }
    }
}

// [ag] Version 0.177.4+ag.13 introduced the managed handoff protocol.
fn supports_handoff(release: &str) -> bool {
    release
        .strip_suffix("-aarch64-apple-darwin")
        .and_then(release_version)
        .is_some_and(|(upstream, revision)| {
            revision != 0 && (upstream, revision) >= (semver::Version::new(0, 177, 4), 13)
        })
}

pub(super) fn download_source(
    trigger: UpdateTrigger<'_>,
    current: &str,
    target: &str,
) -> Option<Source> {
    match trigger {
        UpdateTrigger::Scheduled => Some(Source::Scheduled),
        UpdateTrigger::Manual if supports_pair(Path::new(current), target) => Some(Source::Manual),
        UpdateTrigger::Manual | UpdateTrigger::RestoreProduction(_) => None,
    }
}

pub(crate) fn supports_pair(previous: &Path, name: &str) -> bool {
    previous
        .file_name()
        .and_then(|release| release.to_str())
        .is_some_and(supports_handoff)
        && supports_handoff(name)
}

// [ag] A foreground package replacement must not stop a busy daemon or its
// updater before the verified replacement has adopted the existing chats.
pub(crate) async fn handoff_cli(
    daemon: &Daemon,
    root: &Path,
    previous: &Path,
    name: &str,
    staged_package: Option<&Path>,
    target: crate::managed_install::ExecutableIdentity,
    settings: &crate::settings::DaemonSettings,
) -> Result<()> {
    let stage = tempfile::tempdir_in(root)?;
    if let Some(package) = staged_package {
        fs::rename(package, stage.path().join("payload"))?;
    }
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let (control, _) = rolling::Handoff {
        daemon,
        root,
        previous,
        stage: stage.path(),
        name,
        identity: executable_identity(&previous.join("bin/codex")).await?,
        target,
        settings: settings.clone(),
        source: Source::Cli {
            existing: staged_package.is_none(),
        },
    }
    .run(&mut terminate)
    .await?;
    if matches!(control, UpdateLoopControl::Stop) {
        return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
    }

    // The updater cannot replace itself after an installation that the CLI owns.
    let _operation = daemon.acquire_operation_lock().await?;
    let _install = crate::install_lock::acquire_install_lock(root).await?;
    check_selection(
        daemon,
        root,
        &root.join("releases").join(name).canonicalize()?,
    )?;
    let current = daemon.current_installation()?;
    let settings = current.load_settings().await?;
    if settings.auto_update_enabled && crate::update_policy::allowed(&current).await? {
        crate::backend::pid_update_loop_backend(current.backend_paths(&settings))
            .stop()
            .await?;
        current.ensure_managed_updater(&settings).await?;
    }
    Ok(())
}

fn newer_release(installed: &str, manifest: &Manifest) -> Result<Option<String>> {
    let current = release_version(installed).context("Invalid installed daemon version")?;
    let version = format!("{}+ag.{}", manifest.upstream, manifest.revision);
    let target = release_version(&version).context("Invalid fork release version")?;
    ensure!(
        manifest.tag == format!("v{version}"),
        "Fork release tag does not match its manifest"
    );
    ensure!(
        manifest.sha256.len() == 64
            && manifest
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
        "Invalid SHA-256 in the release manifest"
    );
    Ok((target > current).then_some(version))
}

fn stage(root: &Path, version: &str, manifest: &Manifest) -> Result<(tempfile::TempDir, String)> {
    let archive = fork_release::download(&format!(
        "{RELEASES}/download/{}/codex-{TARGET}.tar.gz",
        manifest.tag
    ))
    .context(Operation::Archive)?;
    let stage = tempfile::tempdir_in(root)?;
    let payload = stage.path().join("payload");
    fork_release::unpack(&payload, manifest, archive, fork_release::verify)
        .context(Operation::Verify)?;
    verify_package(&payload, version).context(Operation::Verify)?;
    symlink("bin/codex", payload.join("codex"))?;
    Ok((stage, format!("{version}-{TARGET}")))
}

fn verify_package(payload: &Path, version: &str) -> Result<()> {
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(payload.join("codex-package.json"))?)?;
    ensure!(
        package["version"] == version
            && package["target"] == TARGET
            && package["entrypoint"] == "bin/codex",
        "Fork package metadata does not match the verified release"
    );
    Ok(())
}

pub(super) async fn download(
    http: &impl super::InstallerHttp,
    root: &Path,
    installed: &str,
    manual: bool,
) -> Result<Option<(tempfile::TempDir, String)>> {
    let bytes = http.manifest(manual).await.context(Operation::Manifest)?;
    let manifest: Manifest = serde_json::from_slice(&bytes).context(Operation::ValidateManifest)?;
    let Some(version) = newer_release(installed, &manifest).context(Operation::ValidateManifest)?
    else {
        return Ok(None);
    };
    let directory = root.to_owned();
    tokio::task::spawn_blocking(move || stage(&directory, &version, &manifest))
        .await?
        .map(Some)
}

fn check_selection(daemon: &Daemon, root: &Path, previous: &Path) -> Result<()> {
    let (current_root, current, _) = selected_release(daemon)?;
    ensure!(
        current_root == root && current == previous && daemon.is_stable_standalone_release()?,
        "The daemon package changed during the update"
    );
    Ok(())
}

pub(super) async fn install(
    daemon: &Daemon,
    root: &Path,
    previous: &Path,
    stage: &Path,
    name: &str,
) -> Result<()> {
    let _lock = crate::install_lock::acquire_install_lock(root).await?;
    check_selection(daemon, root, previous)?;
    crate::update_policy::ensure_allowed(daemon).await?;
    publish(root, previous, stage, name)
}

fn publish(root: &Path, previous: &Path, stage: &Path, name: &str) -> Result<()> {
    let release = root.join("releases").join(name);
    fs::rename(stage.join("payload"), &release)?;
    if let Err(error) = select(root, previous, stage, name) {
        fs::rename(&release, stage.join("payload"))?;
        return Err(error);
    }
    Ok(())
}

// [ag] The successor already runs from its final directory during a handoff.
fn select(root: &Path, previous: &Path, stage: &Path, name: &str) -> Result<()> {
    let release = root.join("releases").join(name);
    symlink(previous, stage.join("previous"))?;
    symlink(&release, stage.join("current"))?;
    fs::write(stage.join("auto-update-version"), name)?;
    if let Err(error) = fs::rename(stage.join("current"), root.join("current")) {
        return Err(error).context("Cannot select the new daemon release");
    }
    if let Err(error) = fs::rename(
        stage.join("auto-update-version"),
        root.join("auto-update-version"),
    ) {
        fs::rename(stage.join("previous"), root.join("current"))?;
        return Err(error).context("Cannot publish the automatic daemon update marker");
    }
    if let Err(error) = crate::release_pruning::record_selection(root, Some(previous)) {
        tracing::warn!(%error, "Cannot record the previous daemon release for cleanup");
    }
    Ok(())
}

// [ag] Reserve an idle server for immediate restart. A busy server stays
// available while the updater starts and verifies the next release.
pub(super) async fn apply_download(
    daemon: &Daemon,
    root: &Path,
    previous: &Path,
    stage: &Path,
    name: &str,
    terminate: &mut Signal,
    source: Source,
) -> Result<(UpdateLoopControl, Option<RestartIfRunningOutcome>)> {
    check_selection(daemon, root, previous)?;
    let settings = daemon.load_settings().await?;
    if !source.enabled(settings.auto_update_enabled) {
        return Ok((UpdateLoopControl::Stop, None));
    }
    crate::update_policy::ensure_allowed(daemon).await?;
    let backend = crate::backend::pid_backend(daemon.backend_paths(&settings));
    let previous_bin = previous.join("bin/codex");
    let candidate = stage.join("payload/bin/codex");
    let identity = executable_identity(&previous_bin).await?;
    let target = executable_identity(&candidate).await?;
    let release = root.join("releases").join(name);
    ensure!(
        !release.try_exists()?,
        "The target daemon release already exists"
    );

    let permit = if backend.is_starting_or_running().await? {
        ensure!(
            backend.running_executable_identity().await?.as_ref() == Some(&identity),
            "The running daemon differs from the selected release"
        );
        let prepared = tokio::select! {
            biased;
            _ = terminate.recv() => return Ok((UpdateLoopControl::Stop, None)),
            result = backend.prepare_update(&daemon.socket_path) => result?,
        };
        let Some(permit) = prepared else {
            return rolling::Handoff {
                daemon,
                root,
                previous,
                stage,
                name,
                identity,
                target,
                settings,
                source,
            }
            .run(terminate)
            .await;
        };
        Some(permit)
    } else {
        None
    };

    // [ag] The server allows ten seconds to confirm once work finishes.
    // Reserve time for the final PID check and the confirmation message.
    let preflight = async {
        let operation = daemon.acquire_operation_lock().await?;
        let install = crate::install_lock::acquire_install_lock(root).await?;
        check_selection(daemon, root, previous)?;
        let settings = daemon.load_settings().await?;
        ensure!(
            source.enabled(settings.auto_update_enabled),
            "Automatic daemon updates are disabled"
        );
        crate::update_policy::ensure_allowed(daemon).await?;
        ensure!(
            executable_identity(&previous_bin).await? == identity
                && executable_identity(&candidate).await? == target
                && !release.try_exists()?,
            "The daemon executables changed during the update"
        );
        if permit.is_none() {
            ensure!(
                !backend.is_starting_or_running().await?
                    && crate::client::probe(&daemon.socket_path).await.is_err(),
                "A server started while preparing the daemon update"
            );
        }
        anyhow::Ok((operation, install, settings))
    };
    let (_operation, _install, settings) = tokio::select! {
        biased;
        _ = terminate.recv() => return Ok((UpdateLoopControl::Stop, None)),
        result = tokio::time::timeout(Duration::from_secs(8), preflight) => {
            result.context("The daemon update could not lock and verify the release in time. Retry after other daemon operations finish.")??
        }
    };

    let outcome = if let Some(permit) = permit {
        let recovery = daemon.recovery_file()?;
        permit.confirm().await?;
        replace(
            root,
            previous,
            stage,
            name,
            &recovery,
            |bin| {
                let settings = &settings;
                async move { daemon.launch_replacement(settings, &bin).await }
            },
            async {
                if backend.is_starting_or_running().await? {
                    let mut expected = target.clone();
                    expected.path_digest = Some(crate::managed_install::path_digest(
                        &release.join("bin/codex").canonicalize()?,
                    ));
                    ensure!(
                        backend.running_executable_identity().await? == Some(expected),
                        "A different daemon now owns the server socket"
                    );
                    backend.stop().await?;
                }
                Ok(())
            },
        )
        .await?;
        RestartIfRunningOutcome::Restarted
    } else {
        publish(root, previous, stage, name)?;
        RestartIfRunningOutcome::NotRunning
    };
    selected(daemon, root, name, &settings, source).await;
    Ok((UpdateLoopControl::Continue, Some(outcome)))
}

async fn selected(
    daemon: &Daemon,
    root: &Path,
    name: &str,
    settings: &crate::settings::DaemonSettings,
    source: Source,
) {
    crate::diagnostics::event(
        "package_selected",
        serde_json::json!({
            "release": name, "trigger": source.label(),
        }),
    );
    if let Err(error) = crate::release_pruning::prune(daemon, root, settings).await {
        tracing::debug!(%error, "skipped daemon release pruning");
    }
}

// [ag] The new daemon consumes its recovery snapshot before reporting readiness.
// Save a copy for the previous release until the replacement answers the probe.
async fn replace<Launch>(
    root: &Path,
    previous: &Path,
    stage: &Path,
    name: &str,
    recovery: &Path,
    launch: impl Fn(PathBuf) -> Launch,
    stop_failed: impl Future<Output = Result<()>> + Send,
) -> Result<()>
where
    Launch: Future<Output = Result<()>> + Send,
{
    let release = root.join("releases").join(name);
    let mut snapshot = None;
    let update = async {
        let saved = daemon_recovery::read_snapshot(recovery)?;
        fs::copy(
            root.join("auto-update-version"),
            stage.join("previous-version"),
        )?;
        publish(root, previous, stage, name)?;
        snapshot = Some(saved);
        launch(release.join("bin/codex")).await
    }
    .await;
    let Err(error) = update else {
        return Ok(());
    };
    let started = std::time::Instant::now();
    let rollback = async {
        if let Some(snapshot) = snapshot {
            stop_failed.await?;
            fs::rename(stage.join("previous"), root.join("current"))?;
            fs::rename(
                stage.join("previous-version"),
                root.join("auto-update-version"),
            )?;
            if let Err(error) = fs::rename(&release, stage.join("payload")) {
                tracing::warn!(%error, "Cannot retire the failed daemon release");
            }
            if let Err(error) = crate::release_pruning::record_selection(root, None) {
                tracing::warn!(%error, "Cannot record the restored daemon release");
            }
            daemon_recovery::write_snapshot(recovery, &snapshot)?;
        }
        launch(previous.join("bin/codex")).await
    }
    .await;
    crate::diagnostics::result("daemon_rollback", started, rollback)
        .with_context(|| format!("Daemon rollback failed after update error: {error:#}"))?;
    Err(error).context("Daemon update failed. Restored the previous release")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ag_manual_updates_use_handoff_without_enabling_scheduled_updates() {
        let previous = "0.177.4+ag.13-aarch64-apple-darwin";
        let target = "0.177.4+ag.14-aarch64-apple-darwin";
        let source = download_source(UpdateTrigger::Manual, previous, target).unwrap();
        assert_eq!(source, Source::Manual);
        assert!(source.enabled(false));
        assert!(!Source::Scheduled.enabled(false));
        assert!(supports_pair(Path::new(previous), target));
        for unsupported in [
            "0.177.4+ag.12-aarch64-apple-darwin",
            "0.177.4-aarch64-apple-darwin",
            "0.178.0-aarch64-apple-darwin",
            "0.177.4+ag.14-x86_64-apple-darwin",
            "local-build-aarch64-apple-darwin",
        ] {
            assert_eq!(
                download_source(UpdateTrigger::Manual, unsupported, target),
                None
            );
            assert!(!supports_pair(Path::new(previous), unsupported));
        }
        assert_eq!(
            download_source(UpdateTrigger::RestoreProduction(previous), previous, target),
            None
        );
    }

    #[test]
    fn ag_daemon_updates_exclude_a_second_installer_until_release() -> Result<()> {
        let home = tempfile::tempdir()?;
        let owner = claim_update(home.path())?;
        assert!(claim_update(home.path()).is_err());
        drop(owner);
        drop(claim_update(home.path())?);
        Ok(())
    }

    #[test]
    fn ag_reverts_daemon_selection_if_marker_publication_fails() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let previous = root.join("releases/old");
        let stage = root.join("stage");
        fs::create_dir_all(&previous)?;
        fs::create_dir_all(stage.join("payload"))?;
        symlink(&previous, root.join("current"))?;
        fs::create_dir(root.join("auto-update-version"))?;

        assert!(publish(root, &previous, &stage, "new").is_err());
        assert_eq!(fs::read_link(root.join("current"))?, previous);
        assert!(!root.join("releases/new").exists());
        Ok(())
    }

    #[tokio::test]
    async fn ag_restores_previous_daemon_and_threads_after_failed_update() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        let previous = root.join("releases/old");
        let stage = root.join("stage");
        let recovery = root.join("loaded-threads.json");
        fs::create_dir_all(previous.join("bin"))?;
        fs::create_dir_all(stage.join("payload/bin"))?;
        fs::write(previous.join("bin/codex"), "old")?;
        fs::write(stage.join("payload/bin/codex"), "new")?;
        symlink(&previous, root.join("current"))?;
        fs::write(root.join("auto-update-version"), "old")?;
        let threads = ["active".to_string()].into_iter().collect();
        daemon_recovery::write_candidates(&recovery, &threads)?;

        use std::sync::atomic::AtomicBool;
        use std::sync::atomic::Ordering;

        let stopped = AtomicBool::new(false);
        let restored = std::cell::Cell::new(false);
        let launch = |bin: PathBuf| -> Result<()> {
            assert_eq!(
                fs::read_to_string(&bin)?,
                fs::read_to_string(root.join("auto-update-version"))?
            );
            assert_eq!(
                root.join("current/bin/codex").canonicalize()?,
                bin.canonicalize()?
            );
            if bin.starts_with(&previous) {
                assert!(stopped.load(Ordering::Relaxed));
                assert_eq!(daemon_recovery::read_candidates(&recovery)?, threads);
                restored.set(true);
                return Ok(());
            }
            fs::remove_file(&recovery)?;
            anyhow::bail!("The replacement failed its readiness check")
        };
        let failure = replace(
            root,
            &previous,
            &stage,
            "new",
            &recovery,
            |bin| std::future::ready(launch(bin)),
            async {
                stopped.store(true, Ordering::Relaxed);
                Ok(())
            },
        )
        .await
        .unwrap_err();
        assert_eq!(
            failure.root_cause().to_string(),
            "The replacement failed its readiness check"
        );
        assert!(restored.get());
        assert!(!root.join("releases/new").exists());
        Ok(())
    }

    #[test]
    fn ag_selects_fork_revisions_numerically_and_checks_the_tag() {
        let mut release = Manifest {
            upstream: "0.177.3".into(),
            revision: 10,
            tag: "v0.177.3+ag.10".into(),
            sha256: "a".repeat(64),
        };
        assert_eq!(
            newer_release("0.177.3", &release).unwrap().as_deref(),
            Some("0.177.3+ag.10")
        );
        assert!(newer_release("0.178.0", &release).unwrap().is_none());
        assert_eq!(
            newer_release("0.177.3+ag.9", &release).unwrap().as_deref(),
            Some("0.177.3+ag.10")
        );
        assert!(newer_release("0.177.3+ag.10", &release).unwrap().is_none());
        assert!(newer_release("0.178.0+ag.1", &release).unwrap().is_none());
        release.sha256.clear();
        assert!(newer_release("0.177.3+ag.9", &release).is_err());
        release.sha256 = "a".repeat(64);
        release.tag = "v0.177.3+ag.9".into();
        assert!(newer_release("0.177.3+ag.9", &release).is_err());
    }
}
