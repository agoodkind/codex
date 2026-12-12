use crate::history_cell::ForkStatus;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use semver::Version;
use serde::Deserialize;
use serde::Serialize;
use std::fs;
use std::fs::File;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::RwLock;

mod install;
mod prune;
#[cfg(test)]
mod tests;

const STATUS: &str = "https://raw.githubusercontent.com/agoodkind/codex/status/status.json";
const RELEASES: &str = "https://github.com/agoodkind/codex/releases";
const UPSTREAM: &str = "https://github.com/openai/codex/releases/latest";
const CACHE: &str = "health.json";
const MAX_AGE: Duration = Duration::hours(6);

#[derive(Debug, thiserror::Error)]
#[error("Fork installation failed. {0}")]
struct InstallFailed(String);

fn failure_banner(error: &anyhow::Error) -> ForkStatus {
    match error.downcast_ref::<InstallFailed>() {
        Some(InstallFailed(url)) => ForkStatus {
            label: "Install failed",
            link: Some(("Release".to_owned(), url.clone())),
        },
        None => ForkStatus {
            label: "Unknown",
            link: None,
        },
    }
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
    pr: Option<u64>,
}

#[derive(Deserialize)]
struct Manifest {
    upstream: String,
    revision: u64,
    sha256: String,
    tag: String,
}

#[derive(Deserialize, Serialize)]
struct Health {
    checked: DateTime<Utc>,
    status: Status,
    latest: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Inspect,
    Install,
    Startup,
}

impl Health {
    fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus {
        let status = &self.status;
        let label = match status.state {
            State::Blocked if status.detail.to_ascii_lowercase().contains("conflict") => "Conflict",
            State::Blocked => "Blocked",
            State::Integrating if now - status.updated_at > MAX_AGE => "Stale",
            State::Integrating if status.url.contains("/pull/") => "Checking",
            State::Integrating => "Building",
            State::Published => match self.latest.as_deref() {
                Some(tag) if tag == running => "Current",
                Some(_) if mode == Mode::Inspect => "Update available",
                Some(_) => "Update ready",
                None => "Unknown",
            },
        };
        let pull = status.pr.or_else(|| {
            status
                .url
                .strip_prefix("https://github.com/agoodkind/codex/pull/")?
                .parse()
                .ok()
        });
        let link = if let Some(number) = pull.filter(|number| *number > 0) {
            Some((
                format!("PR #{number}"),
                format!("https://github.com/agoodkind/codex/pull/{number}"),
            ))
        } else if let Some(run) = status
            .url
            .strip_prefix("https://github.com/agoodkind/codex/actions/runs/")
            && let Ok(number) = run.split('/').next().unwrap_or_default().parse::<u64>()
        {
            Some((
                "Run".to_owned(),
                format!("https://github.com/agoodkind/codex/actions/runs/{number}"),
            ))
        } else {
            None
        };
        ForkStatus { label, link }
    }

    fn display(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> String {
        let status = &self.status;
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

fn stable(value: &str) -> Result<Version> {
    let version = Version::parse(value)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "Expected a stable upstream release"
    );
    Ok(version)
}

fn request(url: &str) -> Command {
    let mut curl = Command::new("/usr/bin/curl");
    curl.args([
        "-q",
        "--silent",
        "--fail",
        "--proto",
        "=https",
        "--connect-timeout",
        "5",
        "--url",
        url,
    ]);
    curl
}

fn metadata(url: &str) -> Result<Vec<u8>> {
    let mut curl = request(url);
    if url == UPSTREAM {
        curl.args(["--output", "/dev/null", "--write-out", "%{redirect_url}"]);
    } else {
        curl.arg("--location");
    }
    let output = curl
        .args(["--max-time", "15", "--max-filesize", "65536"])
        .output()?;
    ensure!(output.status.success(), "Cannot fetch {url}");
    Ok(output.stdout)
}

fn download(url: &str) -> Result<File> {
    let archive = tempfile::tempfile()?;
    let output = request(url)
        .args([
            "--location",
            "--max-time",
            "300",
            "--max-filesize",
            "536870912",
        ])
        .stdout(archive.try_clone()?)
        .output()?;
    ensure!(output.status.success(), "Cannot download {url}");
    Ok(archive)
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
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("update.lock"))?;
    lock.try_lock()
        .context("Another fork update may be running")?;
    if mode == Mode::Startup
        && let Err(error) = prune::obsolete(root, running, prune::mapped_files)
    {
        tracing::warn!("Cannot clean up older fork packages. Will retry at startup. {error:#}");
    }
    let redirect = String::from_utf8(fetch(UPSTREAM)?)?;
    let latest = stable(
        redirect
            .strip_prefix("https://github.com/openai/codex/releases/tag/rust-v")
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
    ensure!(
        stable(&status.upstream)? == latest,
        "Fork status does not cover OpenAI {latest}. https://github.com/agoodkind/codex/actions"
    );
    let mut health = Health {
        checked: now,
        status,
        latest: None,
    };
    if matches!(health.status.state, State::Published) {
        let manifest: Manifest = serde_json::from_slice(&fetch(&format!(
            "{RELEASES}/latest/download/manifest.json"
        ))?)
        .context("Invalid fork release manifest")?;
        let target = (stable(&manifest.upstream)?, manifest.revision);
        let tag = format!("v{}+ag.{}", target.0, target.1);
        ensure!(
            manifest.tag == tag && target.1 > 0 && target.0 == latest,
            "Inconsistent fork release manifest"
        );
        let current = (stable(running.0)?, running.1);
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
                let url = format!("{RELEASES}/download/{tag}/codex-aarch64-apple-darwin.tar.gz");
                archive(&url)
                    .and_then(|file| install::install(root, &manifest, file, verify))
                    .with_context(|| InstallFailed(format!("{RELEASES}/tag/{tag}")))?;
            }
        }
        health.latest = Some(tag);
    }
    let cache = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(cache.as_file(), &health)?;
    cache.persist(root.join(CACHE))?;
    Ok(health)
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
    Ok((
        env!("CARGO_PKG_VERSION"),
        option_env!("CODEX_FORK_REVISION")
            .context("Build with CODEX_FORK_REVISION")?
            .parse()?,
    ))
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
    let cached = location().and_then(|root| {
        let bytes = fs::read(root.join(CACHE))?;
        Ok(serde_json::from_slice::<Health>(&bytes)?)
    });
    let status = match cached {
        Ok(health) => health.banner(
            Utc::now(),
            &format!("v{}", crate::cli_version()),
            Mode::Inspect,
        ),
        Err(error) => {
            tracing::debug!("Cannot read cached fork status. {error:#}");
            ForkStatus {
                label: "Checking",
                link: None,
            }
        }
    };
    Arc::new(RwLock::new(status))
});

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
                    failure_banner(&error)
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
