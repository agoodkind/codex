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

mod monitor;
pub(crate) use monitor::Monitor;
pub(crate) use monitor::monitor;
pub use monitor::revalidate;
pub use monitor::revalidate_for;
#[cfg(target_os = "macos")]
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
        notice: ForkNotice::Unknown,
        latest: previous.latest.clone(),
        upstream: previous.upstream.clone(),
        published: previous.published.clone(),
        fork_published: previous.fork_published.clone(),
        checked: previous.checked.clone(),
        ..Default::default()
    };
    if let Some(InstallFailed(tag)) = error.downcast_ref::<InstallFailed>() {
        status.notice = ForkNotice::InstallFailed(tag.clone());
        if status.latest.as_ref() != Some(tag) {
            status.fork_published = None;
        }
        status.latest = Some(tag.clone());
        status.upstream = tag
            .strip_prefix('v')
            .and_then(|tag| tag.split_once("+ag."))
            .map(|(base, _)| base.to_owned());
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

impl Health {
    fn read(root: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(root.join(CACHE))?)?)
    }

    fn upstream(&self) -> &str {
        self.waiting_for.as_deref().unwrap_or(&self.status.upstream)
    }

    fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus {
        let status = &self.status;
        let mut banner = ForkStatus {
            upstream: Some(self.upstream().to_owned()),
            latest: self.latest.clone(),
            published: self.published_at.map(publication::local_time),
            fork_published: self.fork_published_at.map(publication::local_time),
            checked: Some(publication::local_time(self.checked)),
            ..Default::default()
        };
        if let Some(version) = &self.waiting_for {
            banner.notice = ForkNotice::Waiting(version.clone());
            return banner;
        }
        let base = running.trim_start_matches('v').split('+').next();
        banner.notice = match status.state {
            State::Blocked if status.detail.to_ascii_lowercase().contains("conflict") => {
                ForkNotice::Conflict(status.upstream.clone())
            }
            State::Blocked => ForkNotice::Blocked(status.upstream.clone()),
            State::Integrating if now - status.updated_at > MAX_AGE => ForkNotice::Stale,
            State::Integrating if status.url.contains("/pull/") => {
                ForkNotice::Testing(status.upstream.clone())
            }
            State::Integrating if base == Some(status.upstream.as_str()) => {
                let build = status
                    .detail
                    .strip_prefix("Building ")
                    .filter(|version| install::fork_version(version).is_some())
                    .map(str::to_owned);
                ForkNotice::BuildingRevision(build)
            }
            State::Integrating => ForkNotice::Building(status.upstream.clone()),
            State::Published => match &self.latest {
                Some(tag) if tag == running => ForkNotice::Current,
                // [ag] A new CLI can start with the previous release's cache.
                Some(tag) if mode == Mode::Inspect => {
                    match (install::fork_version(tag), install::fork_version(running)) {
                        (Some(latest), Some(current)) if latest > current => {
                            ForkNotice::Available(tag.clone())
                        }
                        (Some(_), Some(_)) => return ForkStatus::default(),
                        _ => ForkNotice::Unknown,
                    }
                }
                Some(tag) => ForkNotice::Ready(tag.clone()),
                None => ForkNotice::Unknown,
            },
        };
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
        if let Some(version) = &self.waiting_for {
            return format!("OpenAI v{version} · New release waiting to start integration");
        }
        let version = &status.upstream;
        let link = &status.url;
        match status.state {
            State::Blocked => format!(
                "Fork {running} is running. The update for {version} is blocked. {} {link}",
                status.detail
            ),
            State::Integrating if now - status.updated_at > MAX_AGE => {
                format!(
                    "Fork {running} is running. Integration status for {version} is stale. Last update {}. {link}",
                    status.updated_at
                )
            }
            State::Integrating => format!(
                "Fork {running} is running. The fork is integrating OpenAI {version}. {link}"
            ),
            State::Published => match self.latest.as_deref() {
                Some(latest) if latest == running => format!("Fork {running} is current."),
                Some(latest) if mode != Mode::Inspect => format!(
                    "Fork {running} is running. Fork {latest} is ready for the next launch."
                ),
                Some(latest) => format!(
                    "Fork {running} is running. Fork {latest} is available. {RELEASES}/tag/{latest}"
                ),
                None => format!(
                    "Fork {running} is running. Update status is unknown. Last check {}.",
                    self.checked
                ),
            },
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
    check_locked(root, mode, running, now, fetch, archive, verify)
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
    let redirect = String::from_utf8(fetch(UPSTREAM)?)?;
    let latest = stable(
        redirect
            .strip_prefix(TAG_PREFIX)
            .context("Invalid OpenAI release redirect")?,
    )?;
    let status: Status = serde_json::from_slice(&fetch(STATUS)?).context("Invalid fork status")?;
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
    let published = waiting_for.is_none() && matches!(status.state, State::Published);
    let mut health = Health {
        checked: now,
        status,
        latest: None,
        waiting_for,
        published_at: None,
        fork_published_at: None,
    };
    let manifest = || -> Result<Manifest> {
        let manifest: Manifest = serde_json::from_slice(&fetch(&format!(
            "{RELEASES}/latest/download/manifest.json"
        ))?)
        .context("Invalid fork release manifest")?;
        let version = stable(&manifest.upstream)?;
        ensure!(
            manifest.tag == format!("v{version}+ag.{}", manifest.revision)
                && manifest.revision > 0
                && version <= latest,
            "Inconsistent fork release manifest"
        );
        Ok(manifest)
    };
    // [ag] GitHub can serve a published revision while it builds the next one.
    let current = (stable(running.0)?, running.1);
    let candidate = match manifest() {
        Ok(manifest) => {
            let target = (stable(&manifest.upstream)?, manifest.revision);
            ensure!(
                !published || target.0 == latest,
                "Inconsistent fork release manifest"
            );
            health.latest = Some(manifest.tag.clone());
            (published || (mode == Mode::Startup && target > current)).then_some((manifest, target))
        }
        Err(error) if published => return Err(error),
        Err(error) => {
            tracing::warn!("Cannot read the latest fork version. {error:#}");
            None
        }
    };
    if let Some((manifest, target)) = candidate {
        let tag = &manifest.tag;
        ensure!(
            target >= current,
            "The release is older than the running fork"
        );
        if mode != Mode::Inspect {
            let selected = match fs::read_link(root.join("current")) {
                Ok(path) => {
                    let selected_tag = path
                        .file_name()
                        .and_then(|part| part.to_str())
                        .context("Invalid current package")?;
                    let (base, revision) = selected_tag
                        .strip_prefix('v')
                        .and_then(|tag| tag.split_once("+ag."))
                        .context("Invalid current package version")?;
                    Some((stable(base)?, revision.parse::<u64>()?))
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            ensure!(
                selected.as_ref() <= Some(&target),
                "Refusing to downgrade the selected fork"
            );
            if selected.as_ref() != Some(&target) || !root.join("current/bin/codex").is_file() {
                if mode == Mode::Startup && monitor::failed_release(root, tag)? {
                    return Err(InstallFailed(tag.clone()).into());
                }
                let url = format!("{RELEASES}/download/{tag}/codex-aarch64-apple-darwin.tar.gz");
                archive(&url)
                    .and_then(|file| {
                        install::install(root, &manifest, file, |check| {
                            // [ag] Reject incorrect package metadata before changing current.
                            if let install::Check::Version(cli, expected) = &check {
                                monitor::verify_metadata(cli, expected)?;
                            }
                            verify(check)
                        })
                    })
                    .with_context(|| InstallFailed(tag.clone()))?;
            }
        }
    }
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
        match publication::fork_published_at(tag, &fetch) {
            Ok(timestamp) => health.fork_published_at = Some(timestamp),
            Err(error) => tracing::warn!("Cannot read the fork publication time. {error:#}"),
        }
    }
    if health.published_at.is_none() {
        match fetch(&redirect).and_then(|html| publication::published_at(&html)) {
            Ok(timestamp) => health.published_at = Some(timestamp),
            Err(error) => tracing::warn!("Cannot read the OpenAI publication time. {error:#}"),
        }
    }
    let cache = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(cache.as_file(), &health)?;
    cache.persist(root.join(CACHE))?;
    Ok(health)
}

#[cfg(target_os = "macos")]
pub(crate) fn installed_cli_version() -> Result<String> {
    install::executable_version(&location()?.join("current/bin/codex"))
}

fn location() -> Result<PathBuf> {
    ensure!(
        cfg!(all(target_os = "macos", target_arch = "aarch64")),
        "Fork releases require macOS on Apple Silicon"
    );
    Ok(dirs::home_dir()
        .context("Cannot locate the home directory")?
        .join(".codex/packages/agoodkind"))
}

fn running() -> Result<(&'static str, u64)> {
    match crate::cli_version().split_once("+ag.") {
        Some((version, revision)) => Ok((version, revision.parse()?)),
        None => Ok((crate::version::CODEX_CLI_VERSION, 0)),
    }
}

fn refresh(root: &Path, mode: Mode) -> Result<Health> {
    fs::create_dir_all(root)?;
    let (version, revision) = running()?;
    check(
        root,
        mode,
        (version, revision),
        Utc::now(),
        metadata,
        download,
        install::verify,
    )
}

pub fn update() -> Result<String> {
    let root = location()?;
    let health = refresh(&root, Mode::Install)?;
    Ok(health.display(
        Utc::now(),
        &format!("v{}", crate::cli_version()),
        Mode::Install,
    ))
}

fn startup_mode(root: &Path, executable: &Path) -> Result<Mode> {
    let selected = root.join("current/bin/codex");
    if selected.is_file() && selected.canonicalize()? == executable.canonicalize()? {
        return Ok(Mode::Startup);
    }
    Ok(Mode::Inspect)
}

static BANNER: LazyLock<Arc<RwLock<ForkStatus>>> = LazyLock::new(|| {
    let cached = location().and_then(|root| Health::read(&root));
    let status = match cached {
        Ok(health) => health.banner(
            Utc::now(),
            &format!("v{}", crate::cli_version()),
            Mode::Inspect,
        ),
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
    let banner = banner();
    std::thread::Builder::new()
        .name("fork-update".into())
        .spawn(move || {
            let next = match refresh(&root, mode) {
                Ok(health) => {
                    health.banner(Utc::now(), &format!("v{}", crate::cli_version()), mode)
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
