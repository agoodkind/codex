// [ag] Check fork releases at startup and while managed clients are running.
use crate::history_cell::ForkNotice;
use crate::history_cell::ForkStatus;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use codex_app_server_daemon::fork_release as install;
use codex_release_status::Health;
use codex_release_status::HealthDisplay;
use codex_release_status::Mode;
use codex_release_status::publication;
pub(crate) use codex_release_status::release_outdated;
use install::Manifest;
use install::RELEASES;
use install::TAG_PREFIX;
use install::UPSTREAM;
use install::download;
use install::metadata;
use install::stable;
use serde::Deserialize;
use serde::Serialize;
use std::fs;
use std::fs::File;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;

#[cfg(target_os = "macos")]
pub(crate) mod fixed;
mod monitor;
pub(crate) use monitor::Monitor;
pub(crate) use monitor::monitor;
pub use monitor::revalidate;
pub use monitor::revalidate_for;
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) use monitor::rollback;
mod prune;
#[cfg(test)]
mod tests;

const STATUS: &str = "https://raw.githubusercontent.com/agoodkind/codex/status/status.json";
const CACHE: &str = "health.json";

#[derive(Debug, thiserror::Error)]
#[error("Fork installation failed. https://github.com/agoodkind/codex/releases/tag/{0}")]
struct InstallFailed(String);

fn failure_banner(error: &anyhow::Error, previous: &ForkStatus) -> ForkStatus {
    let mut status = ForkStatus {
        notice: ForkNotice::CheckFailed(format!("{error:#}")),
        latest: previous.latest.clone(),
        upstream: previous.upstream.clone(),
        published: previous.published.clone(),
        fork_published: previous.fork_published.clone(),
        checked: previous.checked.clone(),
        ..Default::default()
    };
    if let Some(rejected) = error.downcast_ref::<install::ConfigRejected>() {
        status.notice = ForkNotice::ConfigRejected(rejected.to_string());
    }
    if let Some(InstallFailed(tag)) = error.downcast_ref::<InstallFailed>() {
        status.notice = ForkNotice::InstallFailed(tag.clone());
        if status.latest.as_ref() != Some(tag) {
            status.fork_published = None;
        }
        status.latest = Some(tag.clone());
        status.upstream = tag
            .strip_prefix('v')
            .and_then(install::fork_version)
            .map(|(base, _)| base.to_string());
        if status.upstream != previous.upstream {
            status.published = None;
        }
    }
    status
}

fn read_health(root: &Path) -> Result<Health> {
    Ok(serde_json::from_slice(&fs::read(root.join(CACHE))?)?)
}

// [ag] A child can inherit the open file during a concurrent launch.
// Release the lock when this check ends even if the child still has a copy.
struct UpdateLock(File);

impl UpdateLock {
    fn acquire(root: &Path) -> Result<Self> {
        Self::try_acquire(root)?.context("Another fork update may be running")
    }

    // [ag] Other clients can observe the shared result when the installer finishes.
    fn try_acquire(root: &Path) -> Result<Option<Self>> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("update.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self(file))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        if let Err(error) = self.0.unlock() {
            tracing::warn!(%error, "Cannot release the fork update lock");
        }
    }
}

fn check(
    root: &Path,
    mode: Mode,
    running: (&str, u64),
    now: DateTime<Utc>,
    fetch: impl Fn(&str) -> Result<Vec<u8>>,
    archive: impl Fn(&str) -> Result<File>,
    verify: impl Fn(install::Check<'_>) -> Result<()>,
) -> Result<Health> {
    let _lock = UpdateLock::acquire(root)?;
    if mode != Mode::Inspect {
        monitor::record_check(root, now, None)?;
    }
    let result = check_locked(root, mode, running, now, fetch, archive, verify);
    if mode != Mode::Inspect
        && let Err(error) = &result
    {
        monitor::record_check(root, now, Some(error))?;
    }
    result
}

fn check_locked(
    root: &Path,
    mode: Mode,
    running: (&str, u64),
    now: DateTime<Utc>,
    fetch: impl Fn(&str) -> Result<Vec<u8>>,
    archive: impl Fn(&str) -> Result<File>,
    verify: impl Fn(install::Check<'_>) -> Result<()>,
) -> Result<Health> {
    if mode == Mode::Startup && startup_mode(root, &std::env::current_exe()?)? != Mode::Startup {
        anyhow::bail!("The selected fork changed before the update check");
    }
    if mode == Mode::Startup
        && let Err(error) = prune::obsolete(root, running, prune::in_use)
    {
        tracing::warn!("Cannot clean up older fork packages. Will retry at startup. {error:#}");
    }
    let redirect =
        String::from_utf8(fetch(UPSTREAM).context("Cannot read the latest OpenAI release")?)?;
    let latest = stable(
        redirect
            .strip_prefix(TAG_PREFIX)
            .context("Invalid OpenAI release redirect")?,
    )?;
    let status = fetch(STATUS).context("Cannot read the GitHub build status")?;
    let mut health = Health::from_status(&status, &latest, now)?;
    let current = (stable(running.0)?, running.1);
    let manifest: Manifest = serde_json::from_slice(&fetch(install::MANIFEST_URL)?)
        .context("Cannot read the published fork release")?;
    let target = install::fork_version(manifest.version()).context("Invalid fork release")?;
    ensure!(
        target.0 <= latest,
        "Fork release is ahead of OpenAI {latest}"
    );
    health.latest = Some(manifest.tag.clone());
    if target >= current {
        let tag = &manifest.tag;
        if mode != Mode::Inspect {
            let selected = selected_version(root)?;
            if selected.as_ref() > Some(&target) {
                anyhow::bail!("The selected CLI is newer than the published release");
            }
            if selected.as_ref() != Some(&target)
                || !root.join("current").join(install::ENTRYPOINT).is_file()
            {
                if mode == Mode::Startup && monitor::failed_release(root, tag)? {
                    return Err(InstallFailed(tag.clone()).into());
                }
                let home = codex_utils_home_dir::find_codex_home()?;
                let clock = std::time::SystemTime::now();
                if mode == Mode::Startup
                    && let Some(rejected) =
                        install::recorded_rejection(root, &home, manifest.version(), clock)?
                {
                    return Err(rejected.into());
                }
                // The managed updater installs the package that it shares with this terminal.
                #[cfg(target_os = "macos")]
                let delegated = install::stable::request_update(
                    root,
                    manifest.version(),
                    mode == Mode::Install,
                )?;
                #[cfg(not(target_os = "macos"))]
                let delegated = false;
                if delegated {
                    ensure!(
                        mode != Mode::Install || selected_version(root)?.as_ref() >= Some(&target),
                        "The background updater did not install {tag}. Run `codex update` again."
                    );
                    return finish_check(root, health, &redirect, &fetch);
                }
                let url = format!(
                    "{RELEASES}/download/{tag}/codex-{}.{}",
                    codex_app_server_daemon::FORK_TARGET,
                    install::ARCHIVE_EXT
                );
                let installed = archive(&url).and_then(|file| {
                    install::install_for_update(
                        root,
                        &manifest,
                        file,
                        verify,
                        mode == Mode::Install,
                    )
                });
                if let Err(error) = &installed
                    && let Some(rejected) = error.downcast_ref::<install::ConfigRejected>()
                {
                    // The package is valid. Keep the current CLI until the configuration changes.
                    install::record_rejection(root, &home, rejected, clock)?;
                    return Err(rejected.clone().into());
                }
                installed.with_context(|| InstallFailed(tag.clone()))?;
            }
        }
    }
    finish_check(root, health, &redirect, &fetch)
}

/// Save the published versions for every terminal.
fn finish_check(
    root: &Path,
    mut health: Health,
    redirect: &str,
    fetch: &impl Fn(&str) -> Result<Vec<u8>>,
) -> Result<Health> {
    if let Ok(cached) = read_health(root) {
        if cached.upstream() == health.upstream() {
            health.published_at = cached.published_at;
        }
        if cached.latest == health.latest {
            health.fork_published_at = cached.fork_published_at;
        }
    }
    if health.fork_published_at.is_none()
        && let Some(tag) = health.latest.as_deref()
    {
        match publication::fork_published_at(tag, fetch) {
            Ok(timestamp) => health.fork_published_at = Some(timestamp),
            Err(error) => tracing::warn!("Cannot read the fork publication time. {error:#}"),
        }
    }
    if health.published_at.is_none() {
        match fetch(redirect).and_then(|html| publication::published_at(&html)) {
            Ok(timestamp) => health.published_at = Some(timestamp),
            Err(error) => tracing::warn!("Cannot read the OpenAI publication time. {error:#}"),
        }
    }
    let cache = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(cache.as_file(), &health)?;
    cache.persist(root.join(CACHE))?;
    Ok(health)
}

#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn installed_cli_version() -> Result<String> {
    install::executable_version(&location()?.join("current").join(install::ENTRYPOINT))
}

fn location() -> Result<PathBuf> {
    ensure!(
        crate::uses_fork_updates(),
        "This build does not support fork updates"
    );
    install::package_root()
}

fn running() -> Result<(String, u64)> {
    codex_build_info::release_version(codex_build_info::runtime_version())
        .map(|(version, revision)| (version.to_string(), revision))
        .context("Invalid running release version")
}

fn refresh(root: &Path, mode: Mode) -> Result<Health> {
    fs::create_dir_all(root)?;
    let (version, revision) = running()?;
    check(
        root,
        mode,
        (&version, revision),
        Utc::now(),
        |url| metadata(url, mode == Mode::Install),
        download,
        install::verify,
    )
}

pub fn update() -> Result<String> {
    let root = location()?;
    let health = refresh(&root, Mode::Install)?;
    Ok(health.display(
        Utc::now(),
        &format!("v{}", codex_build_info::runtime_version()),
        Mode::Install,
    ))
}

fn selected_version(root: &Path) -> Result<Option<(semver::Version, u64)>> {
    let current = root.join("current");
    #[cfg(target_os = "macos")]
    if fixed::active(root) {
        return fixed::version(&current.join("bin/codex")).map(Some);
    }
    let path = match fs::read_link(current) {
        Ok(path) => path,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let tag = path
        .file_name()
        .and_then(|part| part.to_str())
        .context("Invalid current package")?;
    ensure!(tag.starts_with('v'), "Invalid current package tag");
    Ok(Some(
        install::fork_version(tag).context("Invalid current package version")?,
    ))
}

fn startup_mode(root: &Path, executable: &Path) -> Result<Mode> {
    let selected = root.join("current").join(install::ENTRYPOINT);
    if selected.is_file() && selected.canonicalize()? == executable.canonicalize()? {
        #[cfg(target_os = "macos")]
        if fixed::active(root)
            && install::executable_version(&selected)? != codex_build_info::runtime_version()
        {
            return Ok(Mode::Inspect);
        }
        return Ok(Mode::Startup);
    }
    Ok(Mode::Inspect)
}

static BANNER: LazyLock<Arc<RwLock<ForkStatus>>> = LazyLock::new(|| {
    let cached = location().and_then(|root| read_health(&root));
    let status = match cached {
        Ok(health) if monitor::fresh(health.checked, Utc::now()) => health.banner(
            Utc::now(),
            &format!("v{}", codex_build_info::runtime_version()),
            Mode::Inspect,
        ),
        Ok(health) => ForkStatus {
            checked: Some(publication::local_time(health.checked)),
            ..Default::default()
        },
        Err(error) => {
            tracing::debug!("Cannot read cached fork status. {error:#}");
            ForkStatus::default()
        }
    };
    Arc::new(RwLock::new(status))
});

// [ag] Coordinate the terminal countdown with the separate daemon reconnect.
mod restart_notice;
pub(crate) use restart_notice::*;

pub(crate) fn banner() -> Arc<RwLock<ForkStatus>> {
    Arc::clone(&BANNER)
}

pub(crate) fn startup(redraw: impl FnOnce() + Send + 'static) -> Result<()> {
    let root = location()?;
    let mode = startup_mode(&root, &std::env::current_exe()?)?;
    refresh_banner(root, mode, redraw)
}

// [ag] Viewing Updates checks metadata without installing a package.
#[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
pub(crate) fn inspect(redraw: impl FnOnce() + Send + 'static) -> Result<()> {
    refresh_banner(location()?, Mode::Inspect, redraw)
}

fn refresh_banner(root: PathBuf, mode: Mode, redraw: impl FnOnce() + Send + 'static) -> Result<()> {
    let banner = banner();
    std::thread::Builder::new()
        .name("fork-update".into())
        .spawn(move || {
            let result = if mode == Mode::Inspect {
                monitor::inspect_health(&root)
            } else {
                refresh(&root, mode)
            };
            let next = match result {
                Ok(health) => {
                    let mode = monitor::banner_mode(&root, health.latest.as_deref());
                    health.banner(
                        Utc::now(),
                        &format!("v{}", codex_build_info::runtime_version()),
                        mode,
                    )
                }
                Err(error) => {
                    tracing::warn!("Cannot refresh fork status. {error:#}");
                    let previous = banner
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    failure_banner(&error, &previous)
                }
            };
            let mut current = banner
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if *current != next {
                *current = next;
                drop(current);
                redraw();
            }
        })?;
    Ok(())
}
