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
mod publication;
#[cfg(test)]
mod tests;

const STATUS: &str = "https://raw.githubusercontent.com/agoodkind/codex/status/status.json";
const RUN_PREFIX: &str = "https://github.com/agoodkind/codex/actions/runs/";
const CACHE: &str = "health.json";
const MAX_AGE: Duration = Duration::hours(6);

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

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Integrating,
    Blocked,
    Published,
}

#[derive(Deserialize, Serialize)]
struct Status {
    upstream: String,
    state: State,
    updated_at: DateTime<Utc>,
    detail: String,
    url: String,
    integration_pr: Option<u64>,
    run: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Health {
    checked: DateTime<Utc>,
    status: Status,
    latest: Option<String>,
    waiting_for: Option<String>,
    published_at: Option<DateTime<Utc>>,
    fork_published_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Inspect,
    Install,
    Startup,
}

// [ag] The CLI and daemon can install a release before every GitHub endpoint agrees.
pub(crate) fn release_outdated<'a>(
    latest: Option<&str>,
    versions: impl IntoIterator<Item = &'a str>,
) -> bool {
    let Some(published) = latest.and_then(install::fork_version) else {
        return false;
    };
    versions
        .into_iter()
        .filter_map(install::fork_version)
        .any(|version| version > published)
}

impl Health {
    fn read(root: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(root.join(CACHE))?)?)
    }

    fn upstream(&self) -> &str {
        self.waiting_for.as_deref().unwrap_or(&self.status.upstream)
    }

    // [ag] A manifest can appear before the workflow finishes updating its build status.
    fn notice(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkNotice {
        if release_outdated(self.latest.as_deref(), [running]) {
            return ForkNotice::Outdated;
        }
        let current = install::fork_version(running);
        let latest = self.latest.as_deref().and_then(install::fork_version);
        if let Some(tag) = &self.latest
            && latest > current
        {
            return match mode {
                Mode::Inspect => ForkNotice::Available(tag.clone()),
                Mode::Install | Mode::Startup => ForkNotice::Ready(tag.clone()),
            };
        }
        if let Some(version) = &self.waiting_for {
            if let Some((base, _)) = &latest
                && base.to_string() == *version
            {
                return ForkNotice::Current;
            }
            return ForkNotice::Waiting(version.clone());
        }
        let status = &self.status;
        let build = status
            .detail
            .strip_prefix("Building ")
            .and_then(|tag| install::fork_version(tag).map(|version| (tag, version)));
        if matches!(status.state, State::Integrating)
            && let Some((_, target)) = &build
            && let Some(known) = latest.as_ref().or(current.as_ref())
            && target <= known
        {
            return if latest.is_some() {
                ForkNotice::Current
            } else {
                ForkNotice::Outdated
            };
        }
        let base = codex_build_info::release_version(running.strip_prefix('v').unwrap_or(running))
            .map(|(base, _)| base.to_string());
        match status.state {
            State::Blocked if status.detail.to_ascii_lowercase().contains("conflict") => {
                ForkNotice::Conflict(status.upstream.clone())
            }
            State::Blocked => ForkNotice::Blocked(status.upstream.clone()),
            State::Integrating if now - status.updated_at > MAX_AGE => ForkNotice::Stale,
            State::Integrating if status.url.contains("/pull/") => {
                ForkNotice::Testing(status.upstream.clone())
            }
            State::Integrating if base.as_deref() == Some(status.upstream.as_str()) => {
                ForkNotice::BuildingRevision(build.map(|(tag, _)| tag.to_owned()))
            }
            State::Integrating => ForkNotice::Building(status.upstream.clone()),
            State::Published if latest.is_some() => ForkNotice::Current,
            State::Published => ForkNotice::Unknown,
        }
    }

    fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus {
        let status = &self.status;
        let mut banner = ForkStatus {
            upstream: Some(self.upstream().to_owned()),
            latest: self.latest.clone(),
            published: self.published_at.map(publication::local_time),
            fork_published: self.fork_published_at.map(publication::local_time),
            checked: Some(publication::local_time(self.checked)),
            notice: self.notice(now, running, mode),
            ..Default::default()
        };
        if self.waiting_for.is_some() || matches!(banner.notice, ForkNotice::Outdated) {
            return banner;
        }
        // [ag] A superseded build can link to a different release.
        if !matches!(status.state, State::Published)
            && matches!(
                banner.notice,
                ForkNotice::Current | ForkNotice::Available(_) | ForkNotice::Ready(_)
            )
        {
            return banner;
        }
        if !matches!(status.state, State::Published)
            && let Some(number) = status.integration_pr.filter(|number| *number > 0)
        {
            banner.link = Some((
                format!("PR #{number}"),
                format!("https://github.com/agoodkind/codex/pull/{number}"),
            ));
        }
        banner.workflow = status
            .run
            .as_deref()
            .or_else(|| status.url.strip_prefix(RUN_PREFIX))
            .and_then(|run| run.parse::<u64>().ok())
            .filter(|run| *run > 0)
            .map(|run| format!("{RUN_PREFIX}{run}"));
        banner
    }

    fn display(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> String {
        let status = &self.status;
        let version = &status.upstream;
        let link = &status.url;
        match self.notice(now, running, mode) {
            ForkNotice::Waiting(upstream) => {
                format!("OpenAI v{upstream} · New release waiting to start integration")
            }
            ForkNotice::Blocked(_) | ForkNotice::Conflict(_) => format!(
                "Fork {running} is running. The update for {version} is blocked. {} {link}",
                status.detail
            ),
            ForkNotice::Stale => format!(
                "Fork {running} is running. Integration status for {version} is stale. Last update {}. {link}",
                status.updated_at
            ),
            ForkNotice::BuildingRevision(Some(tag)) => {
                format!("Fork {running} is running. GitHub is building {tag}. {link}")
            }
            ForkNotice::BuildingRevision(None)
            | ForkNotice::Building(_)
            | ForkNotice::Testing(_) => format!(
                "Fork {running} is running. The fork is integrating OpenAI {version}. {link}"
            ),
            ForkNotice::Current => format!("Fork {running} is current."),
            ForkNotice::Ready(tag) => {
                format!("Fork {running} is running. Fork {tag} is ready for the next launch.")
            }
            ForkNotice::Available(tag) => {
                format!("Fork {running} is running. Fork {tag} is available. {RELEASES}/tag/{tag}")
            }
            notice => format!(
                "Fork {running} is running. {}. Last check {}.",
                notice.message().content,
                self.checked
            ),
        }
    }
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
    let status: Status =
        serde_json::from_slice(&fetch(STATUS).context("Cannot read the GitHub build status")?)
            .context("Invalid fork status")?;
    ensure!(
        status
            .url
            .starts_with("https://github.com/agoodkind/codex/")
            && !status.url.contains(char::is_whitespace)
            && !status.url.contains(char::is_control)
            && !status.detail.contains(char::is_control),
        "Invalid fork status details"
    );
    let integrating = stable(&status.upstream)?;
    ensure!(
        integrating <= latest,
        "Fork status is ahead of OpenAI {latest}"
    );
    let waiting_for = (integrating < latest).then(|| latest.to_string());
    let mut health = Health {
        checked: now,
        status,
        latest: None,
        waiting_for,
        published_at: None,
        fork_published_at: None,
    };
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
    if let Ok(cached) = Health::read(root) {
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
    let cached = location().and_then(|root| Health::read(&root));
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

// [ag] The restart notice changes independently of the shared release check.
fn with_restart_notice<T>(access: impl FnOnce(&RwLock<Option<String>>) -> T) -> T {
    #[cfg(test)]
    {
        // Concurrent header tests each render their own simulated client.
        thread_local! {
            static NOTICE: RwLock<Option<String>> = const { RwLock::new(None) };
        }
        NOTICE.with(access)
    }
    #[cfg(not(test))]
    {
        static NOTICE: RwLock<Option<String>> = RwLock::new(None);
        access(&NOTICE)
    }
}

pub(crate) fn set_restart_notice(notice: Option<String>) -> bool {
    with_restart_notice(|slot| {
        let mut current = slot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *current == notice {
            return false;
        }
        *current = notice;
        true
    })
}

pub(crate) fn restart_notice() -> Option<String> {
    with_restart_notice(|slot| {
        slot.read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    })
}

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
