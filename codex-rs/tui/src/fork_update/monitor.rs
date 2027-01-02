//! [ag] Share release checks between clients, then watch the selected package locally.

use super::*;
use crate::cli_restart::RestartKind;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc;
use std::time::Duration as Wait;

const CHECK_TIME: &str = "last-update-check.json";
const INTERVAL: Duration = Duration::seconds(install::INTERVAL.as_secs() as i64);
const FAILED_RELEASE: &str = "failed-restart-version";
const POLL: Wait = Wait::from_secs(2);

#[cfg(test)]
#[path = "monitor_tests.rs"]
mod tests;

/// Dropping this guard wakes the worker without making shutdown wait for a download.
pub(crate) struct Monitor {
    _stop: mpsc::Sender<()>,
    pub(crate) supports_restart: bool,
}

#[derive(Serialize, Deserialize)]
struct LastCheck {
    at: DateTime<Utc>,
    failure: Option<String>,
    install_failed: Option<String>,
    #[serde(default)]
    config_rejected: Option<install::ConfigRejected>,
}

pub(super) fn fresh(checked: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    codex_release_policy::fresh(checked, now, INTERVAL)
}

pub(super) fn record_check(
    root: &Path,
    now: DateTime<Utc>,
    error: Option<&anyhow::Error>,
) -> Result<()> {
    let stamp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(
        stamp.as_file(),
        &LastCheck {
            at: now,
            failure: error.map(|err| format!("{err:#}")),
            install_failed: error
                .and_then(|err| err.downcast_ref::<InstallFailed>())
                .map(|v| v.0.clone()),
            config_rejected: error
                .and_then(|err| err.downcast_ref::<install::ConfigRejected>())
                .cloned(),
        },
    )?;
    stamp.persist(root.join(CHECK_TIME))?;
    Ok(())
}

fn last_check(root: &Path) -> Result<Option<LastCheck>> {
    match fs::read(root.join(CHECK_TIME)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

impl LastCheck {
    fn result(&self) -> Result<()> {
        use codex_release_status::RecordedFailure;

        match RecordedFailure::read(
            self.install_failed.as_deref(),
            self.config_rejected.as_ref(),
            self.failure.as_deref(),
        ) {
            Some(RecordedFailure::Installation(tag)) => Err(InstallFailed(tag.to_owned()).into()),
            Some(RecordedFailure::Configuration(rejected)) => Err(rejected.clone().into()),
            Some(RecordedFailure::Lookup(reason)) => anyhow::bail!("{reason}"),
            None => Ok(()),
        }
    }
}

pub(super) fn due(root: &Path, now: DateTime<Utc>) -> Result<bool> {
    Ok(!last_check(root)?.is_some_and(|checked| fresh(checked.at, now)))
}

fn scheduled<T>(
    root: &Path,
    now: DateTime<Utc>,
    run: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    if !due(root, now)? {
        return Ok(None);
    }
    let Some(_lock) = UpdateLock::try_acquire(root)? else {
        return Ok(None);
    };
    // A different client may have completed its check before this lock acquisition.
    if !due(root, now)? {
        return Ok(None);
    }
    record_check(root, now, None)?;
    let result = run();
    if let Err(error) = &result {
        record_check(root, now, Some(error))?;
    }
    result.map(Some)
}

fn version(value: &str) -> Result<(semver::Version, u64)> {
    install::fork_version(value).context("Invalid fork version")
}

fn package_version(root: &Path, executable: &Path) -> Result<String> {
    #[cfg(target_os = "macos")]
    if fixed::is_current(root, executable) {
        return install::executable_version(executable);
    }
    let package = executable
        .parent()
        .and_then(Path::parent)
        .context("Invalid fork executable path")?;
    ensure!(
        package.join(install::ENTRYPOINT) == executable,
        "Invalid fork entrypoint"
    );
    let container = package.parent().context("Missing package container")?;
    let suffix = container
        .file_name()
        .and_then(|value| value.to_str())
        .and_then(|value| value.strip_prefix("package-"))
        .context("Invalid fork package directory")?;
    ensure!(
        container.parent() == Some(root)
            && !suffix.is_empty()
            && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()),
        "Unmanaged fork package"
    );
    package
        .file_name()
        .and_then(|value| value.to_str())
        .and_then(|tag| tag.strip_prefix('v'))
        .map(str::to_owned)
        .context("Missing fork package version")
}

fn selected(root: &Path) -> Result<PathBuf> {
    Ok(root
        .join("current")
        .canonicalize()?
        .join(install::ENTRYPOINT))
}

fn managed_executable(root: &Path, executable: &Path, running: &str) -> bool {
    #[cfg(target_os = "macos")]
    if fixed::is_current(root, executable)
        || (fixed::active(root) && executable == root.join("previous/bin/codex"))
    {
        return true;
    }
    package_version(root, executable).as_deref().ok() == Some(running)
}

pub(super) fn verify_package(
    cli: &Path,
    expected: &str,
    verify: impl Fn(install::Check<'_>) -> Result<()>,
) -> Result<()> {
    let package = cli
        .parent()
        .and_then(Path::parent)
        .context("Missing fork package")?;
    install::verify_package(package, expected)?;
    for entry in walkdir::WalkDir::new(package) {
        let entry = entry?;
        if entry.file_type().is_dir() {
            continue;
        }
        ensure!(
            entry.file_type().is_file(),
            "Unexpected link or special file in fork package"
        );
        let file = entry.path();
        let library = file
            .extension()
            .is_some_and(|ext| ext.as_encoded_bytes().eq_ignore_ascii_case(b"dylib"));
        #[cfg(target_os = "macos")]
        if library || entry.metadata()?.permissions().mode() & 0o111 != 0 {
            let signer = install::Signer::for_path(file.strip_prefix(package)?)?;
            verify(install::Check::Signature(file, signer))?;
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (library, file);
    }
    verify(install::Check::Version(cli, expected))
}

fn verify_selected(
    root: &Path,
    candidate: &Path,
    running_version: &str,
    kind: RestartKind,
    verify: impl FnOnce(&Path, &str) -> Result<()>,
) -> Result<()> {
    ensure!(
        selected(root)? == candidate && candidate.canonicalize()? == candidate,
        "The selected CLI changed"
    );
    let metadata = fs::metadata(candidate)?;
    #[cfg(unix)]
    ensure!(
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        "The selected CLI is not executable"
    );
    #[cfg(not(unix))]
    ensure!(metadata.is_file(), "The selected CLI is not executable");
    #[cfg(target_os = "macos")]
    let stamp = fixed::Stamp::from_metadata(&metadata);
    let expected = package_version(root, candidate)?;
    let installed = version(&expected)?;
    let running = version(running_version)?;
    match kind {
        RestartKind::Manual => ensure!(
            installed >= running,
            "The installed CLI is older than the running CLI"
        ),
        RestartKind::Update => ensure!(installed > running, "The selected CLI is not newer"),
    }
    verify(candidate, &expected)?;
    #[cfg(target_os = "macos")]
    stamp.check(candidate)?;
    ensure!(
        selected(root)? == candidate && candidate.canonicalize()? == candidate,
        "The selected CLI changed during verification"
    );
    Ok(())
}

// An explicit update may retry a failed release. Automatic checks wait for a newer one.
pub(super) fn failed_release(root: &Path, tag: &str) -> Result<bool> {
    match fs::read_to_string(root.join(FAILED_RELEASE)) {
        Ok(failed) => Ok(failed == tag),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn rollback(previous: &Path, candidate: &Path) -> Result<()> {
    let root = location()?.canonicalize()?;
    restore_selection(&root, previous, candidate, |cli, expected| {
        verify_package(cli, expected, install::verify)
    })
}

fn restore_selection(
    root: &Path,
    previous: &Path,
    candidate: &Path,
    verify: impl FnOnce(&Path, &str) -> Result<()>,
) -> Result<()> {
    let _lock = UpdateLock::acquire(root)?;
    if selected(root)? != candidate {
        return Ok(());
    }
    let source = package_version(root, previous)?;
    let failed = package_version(root, candidate)?;
    ensure!(
        previous.canonicalize()? == previous && version(&source)? < version(&failed)?,
        "Invalid previous CLI release"
    );
    verify(previous, &source)?;
    let package = previous
        .parent()
        .and_then(Path::parent)
        .context("Missing previous CLI package")?;
    let stage = tempfile::tempdir_in(root)?;
    fs::write(stage.path().join(FAILED_RELEASE), format!("v{failed}"))?;
    fs::rename(stage.path().join(FAILED_RELEASE), root.join(FAILED_RELEASE))?;
    install::select_release(root, package)?;
    Ok(())
}

/// Recheck the current selection just before replacing the running CLI.
pub fn revalidate(candidate: &Path) -> Result<()> {
    revalidate_for(candidate, codex_build_info::runtime_version())
}

/// A supervisor may have already launched a newer CLI than its own executable.
pub fn revalidate_for(candidate: &Path, running_version: &str) -> Result<()> {
    verify_restart(candidate, running_version, RestartKind::Update)
}

pub(crate) fn manual_candidate(home: &Path, cwd: &Path) -> Result<PathBuf> {
    let candidate = selected(&location()?.canonicalize()?)?;
    verify_restart(
        &candidate,
        codex_build_info::runtime_version(),
        RestartKind::Manual,
    )?;
    let version = install::executable_version(&candidate)?;
    install::check_config(&candidate, &version, home, cwd)?;
    Ok(candidate)
}

pub(crate) fn verify_restart(
    candidate: &Path,
    running_version: &str,
    kind: RestartKind,
) -> Result<()> {
    let root = location()?.canonicalize()?;
    verify_selected(&root, candidate, running_version, kind, |cli, expected| {
        verify_package(cli, expected, install::verify)
    })
}

// [ag] A project can override settings that the installer did not read.
fn ready_for_restart(candidate: &Path) -> Result<()> {
    revalidate(candidate)?;
    let home = codex_utils_home_dir::find_codex_home()?;
    let version = install::executable_version(candidate)?;
    install::check_config(candidate, &version, &home, &std::env::current_dir()?)
}

#[derive(PartialEq, Eq)]
struct Package {
    path: PathBuf,
    #[cfg(target_os = "macos")]
    stamp: fixed::Stamp,
}

#[derive(Default)]
struct Selection {
    state: codex_cli_replacement::Selection<Package>,
}

impl Selection {
    fn changed(
        &mut self,
        root: &Path,
        executable: &Path,
        now: std::time::Instant,
        verify: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        self.inspect(
            root,
            executable,
            now,
            |path| package_version(root, path),
            verify,
        )
    }

    fn inspect(
        &mut self,
        root: &Path,
        executable: &Path,
        now: std::time::Instant,
        read_version: impl FnOnce(&Path) -> Result<String>,
        verify: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<Option<PathBuf>> {
        let path = selected(root)?;
        let package = Package {
            path: path.clone(),
            #[cfg(target_os = "macos")]
            stamp: fixed::Stamp::read(&path)?,
        };
        let ready = self.state.inspect(
            package,
            now,
            || read_version(&path),
            |selected_version| {
                #[cfg(target_os = "macos")]
                if path == executable && fixed::is_current(root, &path) {
                    return selected_version == codex_build_info::runtime_version();
                }
                #[cfg(not(target_os = "macos"))]
                let _ = selected_version;
                path == executable
            },
            || verify(&path),
            |error| {
                error
                    .is::<install::ConfigRejected>()
                    .then_some(install::INTERVAL)
            },
        )?;
        Ok(ready.then_some(path))
    }
}

fn change_notice(notice: ForkNotice, notify: &impl Fn()) {
    let mut current = BANNER
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if current.notice != notice {
        current.notice = notice;
        drop(current);
        notify();
    }
}

fn replace_status(next: ForkStatus, notify: &impl Fn()) {
    let mut current = BANNER
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *current != next {
        *current = next;
        drop(current);
        notify();
    }
}

fn automatic(root: &Path, now: DateTime<Utc>, notify: &impl Fn()) -> Result<Option<Health>> {
    scheduled(root, now, || {
        if !root.join(CACHE).is_file() {
            change_notice(ForkNotice::Checking, notify);
        }
        let (version, revision) = running()?;
        check_locked(
            root,
            Mode::Startup,
            (&version, revision),
            now,
            |url| metadata(url, false),
            |url| {
                if set_restart_notice(Some("Downloading update…".into())) {
                    notify();
                }
                let result = download(url);
                if set_restart_notice(None) {
                    notify();
                }
                result
            },
            install::verify,
        )
    })
}

fn poll_health(
    root: &Path,
    executable: &Path,
    cache_time: &mut Option<std::time::SystemTime>,
    notify: &impl Fn(),
) -> Result<Option<Health>> {
    // A postponed client must leave the installation check to the selected CLI.
    let result = if startup_mode(root, executable)? == Mode::Startup {
        automatic(root, Utc::now(), notify)
    } else {
        Ok(None)
    };
    let mut modified = None;
    for name in [CACHE, CHECK_TIME] {
        match fs::metadata(root.join(name)) {
            Ok(metadata) => modified = modified.max(Some(metadata.modified()?)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let changed = std::mem::replace(cache_time, modified) != modified;
    match result {
        Ok(None) if changed && modified.is_some() => {
            if let Some(check) = last_check(root)? {
                check.result()?;
            }
            if root.join(CACHE).is_file() {
                let health = read_health(root)?;
                if fresh(health.checked, Utc::now()) {
                    return Ok(Some(health));
                }
            }
            change_notice(ForkNotice::Checking, notify);
            Ok(None)
        }
        other => other,
    }
}

pub(super) fn inspect_health(root: &Path) -> Result<Health> {
    let now = Utc::now();
    if let Some(check) = last_check(root)?
        && fresh(check.at, now)
    {
        check.result()?;
    }
    if let Ok(health) = read_health(root)
        && fresh(health.checked, now)
    {
        return Ok(health);
    }
    refresh(root, Mode::Inspect)
}

pub(super) fn banner_mode(root: &Path, latest: Option<&str>) -> Mode {
    if let Some(tag) = latest
        && let Ok(path) = selected(root)
        && let Ok(version) = package_version(root, &path)
        && tag.strip_prefix('v') == Some(version.as_str())
    {
        Mode::Startup
    } else {
        Mode::Inspect
    }
}

pub(crate) fn monitor(
    notify: impl Fn() + Send + 'static,
    server_release: impl Fn() -> Option<String> + Send + 'static,
    candidate: impl Fn(String, Option<PathBuf>) + Send + 'static,
) -> Result<Monitor> {
    let (stop, stopped) = mpsc::channel();
    let root = location()?;
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    let executable = crate::cli_restart::original_executable()
        .context("The CLI has not initialized")?
        .to_path_buf();
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let executable = std::env::current_exe()?.canonicalize()?;
    let running_version = codex_build_info::runtime_version();
    if !root.is_dir()
        || version(running_version).is_err()
        || !managed_executable(&root.canonicalize()?, &executable, running_version)
    {
        startup(notify)?;
        return Ok(Monitor {
            _stop: stop,
            supports_restart: false,
        });
    }
    let root = root.canonicalize()?;
    std::thread::Builder::new()
        .name("fork-update".into())
        .spawn(move || {
            let mut selection = Selection::default();
            let mut cache_time = None;
            let running = format!("v{running_version}");
            while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
                let now = std::time::Instant::now();
                match selection.changed(&root, &executable, now, ready_for_restart) {
                    Ok(Some(path)) if stopped.try_recv() == Err(mpsc::TryRecvError::Empty) => {
                        if let Some(version) = selection.state.version() {
                            candidate(version.to_owned(), Some(path));
                        }
                    }
                    Ok(Some(_)) => break,
                    Ok(None) => {}
                    Err(error) => {
                        tracing::warn!("Cannot restart with the selected CLI. {error:#}");
                        if let Some(rejected) = error.downcast_ref::<install::ConfigRejected>() {
                            if let Some(version) = selection.state.version() {
                                candidate(version.to_owned(), None);
                            }
                            change_notice(
                                ForkNotice::ConfigRejected(rejected.to_string()),
                                &notify,
                            );
                        }
                    }
                }
                let observed = server_release();
                let chosen = selection.state.version();
                let result = poll_health(&root, &executable, &mut cache_time, &notify);
                if stopped.try_recv() != Err(mpsc::TryRecvError::Empty) {
                    break;
                }
                match result {
                    Err(error) => {
                        tracing::warn!("Cannot refresh fork status. {error:#}");
                        let next = failure_banner(
                            &error,
                            &BANNER
                                .read()
                                .unwrap_or_else(std::sync::PoisonError::into_inner),
                        );
                        replace_status(next, &notify);
                    }
                    Ok(Some(health)) => {
                        let mode = banner_mode(&root, health.latest.as_deref());
                        replace_status(health.banner(Utc::now(), &running, mode), &notify)
                    }
                    Ok(None) => {}
                }
                let cached = BANNER
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let stale = release_outdated(
                    cached.latest.as_deref(),
                    [observed.as_deref(), chosen, Some(running_version)]
                        .into_iter()
                        .flatten(),
                ) && !matches!(
                    cached.notice,
                    ForkNotice::InstallFailed(_)
                        | ForkNotice::Checking
                        | ForkNotice::CheckFailed(_)
                        | ForkNotice::ConfigRejected(_)
                        | ForkNotice::Unknown
                );
                drop(cached);
                if stale {
                    change_notice(ForkNotice::Outdated, &notify);
                }
                if stopped.recv_timeout(POLL) != Err(mpsc::RecvTimeoutError::Timeout) {
                    break;
                }
            }
        })?;
    Ok(Monitor {
        _stop: stop,
        supports_restart: true,
    })
}
