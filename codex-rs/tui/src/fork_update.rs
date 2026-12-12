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

mod install;
#[cfg(test)]
mod tests;

const STATUS: &str = "https://raw.githubusercontent.com/agoodkind/codex/status/status.json";
const RELEASES: &str = "https://github.com/agoodkind/codex/releases";
const UPSTREAM: &str = "https://github.com/openai/codex/releases/latest";
const CACHE: &str = "health.json";
const MAX_AGE: Duration = Duration::hours(6);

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
    selected: String,
}

impl Health {
    fn display(&self, now: DateTime<Utc>, running: &str) -> String {
        let status = &self.status;
        let version = &status.upstream;
        let link = &status.url;
        if now - self.checked > MAX_AGE || now - status.updated_at > MAX_AGE {
            return format!("Fork status is stale. Last check {}. {link}", self.checked);
        }
        match status.state {
            State::Blocked => format!(
                "Fork update for {version} is blocked. {} {link}",
                status.detail
            ),
            State::Integrating => format!("The fork is integrating OpenAI {version}. {link}"),
            State::Published if self.selected != running => {
                format!("Fork {} is ready for the next launch.", self.selected)
            }
            State::Published => format!("Fork {running} is current."),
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
    let manifest: Manifest = serde_json::from_slice(&fetch(&format!(
        "{RELEASES}/latest/download/manifest.json"
    ))?)
    .context("Invalid fork release manifest")?;
    let target = (stable(&manifest.upstream)?, manifest.revision);
    let tag = format!("v{}+ag.{}", target.0, target.1);
    ensure!(
        manifest.tag == tag && target.1 > 0 && target.0 <= latest,
        "Inconsistent fork release manifest"
    );
    if matches!(status.state, State::Published) {
        ensure!(
            target.0 == latest,
            "Published fork manifest does not match OpenAI {latest}"
        );
        let current = (stable(running.0)?, running.1);
        ensure!(
            target >= current,
            "The release is older than the running fork"
        );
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
        if selected.as_ref() != Some(&target) {
            let url = format!("{RELEASES}/download/{tag}/codex-aarch64-apple-darwin.tar.gz");
            install::install(root, &manifest, archive(&url)?, verify)
                .with_context(|| format!("Fork installation failed. {RELEASES}/tag/{tag}"))?;
        }
    }
    let health = Health {
        checked: now,
        status,
        selected: tag,
    };
    let cache = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(cache.as_file(), &health)?;
    cache.persist(root.join(CACHE))?;
    Ok(health)
}

fn location() -> Result<PathBuf> {
    ensure!(
        cfg!(target_arch = "aarch64"),
        "Fork releases require Apple Silicon"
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

fn refresh(root: &Path) -> Result<String> {
    let (version, revision) = running()?;
    let health = check(
        root,
        (version, revision),
        Utc::now(),
        metadata,
        download,
        install::verify,
    )?;
    Ok(health.display(Utc::now(), &format!("v{version}+ag.{revision}")))
}

pub fn update() -> Result<String> {
    let root = location()?;
    fs::create_dir_all(&root)?;
    refresh(&root)
}

pub(crate) fn startup(show: impl Fn(String) + Send + 'static) -> Result<()> {
    let root = location()?;
    let (version, revision) = running()?;
    let tag = format!("v{version}+ag.{revision}");
    if !root.join("current/bin/codex").is_file()
        || fs::canonicalize(root.join("current/bin/codex"))?
            != std::env::current_exe()?.canonicalize()?
    {
        return Ok(());
    }
    let (previous, last) = cached_status(&root, &tag, Utc::now());
    show(previous.clone());
    std::thread::Builder::new()
        .name("fork-update".into())
        .spawn(move || {
            let message = refresh(&root).unwrap_or_else(|error| {
                format!("Fork status is unknown. Last successful check {last}. {error:#}")
            });
            if message != previous {
                show(message);
            }
        })?;
    Ok(())
}

fn cached_status(root: &Path, tag: &str, now: DateTime<Utc>) -> (String, String) {
    let cached = fs::read(root.join(CACHE))
        .and_then(|bytes| serde_json::from_slice::<Health>(&bytes).map_err(std::io::Error::from));
    match cached {
        Ok(health) => (health.display(now, tag), health.checked.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (
            "Fork status is unknown. The first check is running.".to_owned(),
            "never".to_owned(),
        ),
        Err(error) => (
            format!("Fork status is unknown. Cannot read the last check. {error}"),
            "unavailable".to_owned(),
        ),
    }
}
