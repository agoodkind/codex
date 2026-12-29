//! [ag] Coordinate GitHub metadata requests across terminals and the managed updater.
use super::METADATA_TIMEOUT;
use super::RequestFailure;
use super::read_metadata;
use super::request;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;

pub const INTERVAL: Duration = Duration::from_secs(60);

pub fn package_root() -> Result<PathBuf> {
    Ok(std::env::home_dir()
        .context("Cannot locate the home directory")?
        .join(".codex/packages/agoodkind"))
}

#[derive(Default, Serialize, Deserialize)]
struct Record {
    attempted: Option<SystemTime>,
    succeeded: Option<SystemTime>,
    retry_at: Option<SystemTime>,
    status: Option<u16>,
    #[serde(default)]
    transient: bool,
    failure: Option<String>,
    etag: Option<String>,
    body: Option<String>,
}

impl Record {
    fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => {
                Ok(serde_json::from_slice(&bytes).context("Invalid release check record")?)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    fn save(&self, path: &Path) -> Result<()> {
        let file =
            tempfile::NamedTempFile::new_in(path.parent().context("Missing release directory")?)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.persist(path)?;
        Ok(())
    }

    fn cached(&self, now: SystemTime, manual: bool) -> Result<Option<Vec<u8>>> {
        if let Some(delay) = self.retry_at.and_then(|t| t.duration_since(now).ok())
            && !delay.is_zero()
        {
            return Err(RequestFailure {
                kind: "http",
                status: self.status,
                retry_after: Some(delay),
                transient: true,
            }
            .into());
        }
        if manual
            || !self
                .attempted
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age < INTERVAL)
        {
            return Ok(None);
        }
        if let Some(reason) = &self.failure {
            if self.transient {
                let error = RequestFailure {
                    kind: if self.status.is_some() {
                        "http"
                    } else {
                        "connection"
                    },
                    status: self.status,
                    retry_after: None,
                    transient: true,
                };
                return Err(anyhow::Error::new(error).context(reason.clone()));
            }
            anyhow::bail!("{reason}");
        }
        Ok(Some(
            self.body
                .as_ref()
                .context("Missing release metadata")?
                .as_bytes()
                .to_vec(),
        ))
    }
}

enum Response {
    Unchanged,
    Fresh { body: String, etag: Option<String> },
}

pub fn metadata(url: &str, manual: bool) -> Result<Vec<u8>> {
    let root = package_root()?.join("checks");
    let source = if url == super::UPSTREAM {
        "upstream"
    } else if url.ends_with("/manifest.json") {
        "manifest"
    } else if url.ends_with("/status.json") {
        "integration"
    } else {
        "publication"
    };
    shared(&root, source, url, manual, SystemTime::now, |etag| {
        let response = request(url, METADATA_TIMEOUT, etag)?;
        if response.status() == ureq::http::StatusCode::NOT_MODIFIED {
            return Ok(Response::Unchanged);
        }
        let etag = response
            .headers()
            .get(ureq::http::header::ETAG)
            .map(|value| value.to_str().map(str::to_owned))
            .transpose()?;
        let body = String::from_utf8(read_metadata(url, response)?)?;
        if url.ends_with("/manifest.json") {
            let manifest: super::Manifest =
                serde_json::from_str(&body).context("Invalid fork manifest")?;
            manifest.validate()?;
        } else if url == super::UPSTREAM {
            super::stable(
                body.strip_prefix(super::TAG_PREFIX)
                    .context("Invalid OpenAI release redirect")?,
            )?;
        } else if url.ends_with("/status.json") {
            serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&body)
                .context("Invalid integration status")?;
        }
        Ok(Response::Fresh { body, etag })
    })
}

fn shared(
    root: &Path,
    source: &str,
    url: &str,
    manual: bool,
    clock: impl Fn() -> SystemTime,
    fetch: impl FnOnce(Option<&str>) -> Result<Response>,
) -> Result<Vec<u8>> {
    fs::create_dir_all(root)?;
    let key = blake3::hash(url.as_bytes()).to_hex();
    let path = root.join(format!("{key}.json"));
    // Readers can reuse an atomic success while another source refreshes.
    let previous = Record::load(&path)?;
    if previous.failure.is_none()
        && let Some(body) = previous.cached(clock(), manual)?
    {
        return Ok(body);
    }
    let lock = open_lock_file(&root.join("metadata.lock"))?;
    lock.lock()?;
    // Read after locking. A competing process may have completed the request.
    let mut record = Record::load(&path)?;
    let now = clock();
    if let Some(body) = record.cached(now, manual)? {
        return Ok(body);
    }
    let recovering = record.failure.is_some();
    record.attempted = Some(now);
    record.retry_at = None;
    record.status = None;
    record.transient = false;
    record.failure = Some("The previous release check did not finish".to_owned());
    record.save(&path)?;
    tracing::debug!(source, manual, "Checking GitHub release metadata");
    let result = fetch(record.etag.as_deref()).and_then(|response| {
        match response {
            Response::Unchanged => ensure!(
                record.body.is_some() && record.etag.is_some(),
                "GitHub reported unchanged metadata without a previous response"
            ),
            Response::Fresh { body, etag } => {
                record.body = Some(body);
                record.etag = etag;
            }
        }
        Ok(())
    });
    let finished = clock();
    if let Err(error) = result {
        record.transient = error
            .downcast_ref::<RequestFailure>()
            .is_some_and(|v| v.transient);
        record.status = error
            .downcast_ref::<RequestFailure>()
            .and_then(|failure| failure.status);
        record.retry_at = error
            .downcast_ref::<RequestFailure>()
            .and_then(|failure| failure.retry_after)
            .and_then(|delay| finished.checked_add(delay));
        record.failure = Some(format!("{error:#}"));
        record.save(&path)?;
        let next = record.retry_at.max(now.checked_add(INTERVAL));
        tracing::warn!(source, ?next, "GitHub release check failed. {error:#}");
        return Err(error);
    }
    record.failure = None;
    record.succeeded = Some(finished);
    record.save(&path)?;
    if recovering {
        tracing::info!(source, "GitHub release check recovered");
    }
    tracing::debug!(source, next = ?now.checked_add(INTERVAL), "GitHub release check succeeded");
    Ok(record
        .body
        .context("Missing release metadata")?
        .into_bytes())
}

#[cfg(test)]
mod tests;
pub(crate) fn open_lock_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    #[cfg(windows)]
    if path
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "Refusing to follow lock symlink",
        ));
    }
    options.open(path)
}
