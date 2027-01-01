//! [ag] Coordinate GitHub metadata requests across terminals and the managed updater.
use super::METADATA_TIMEOUT;
use super::RequestFailure;
use super::read_metadata;
use super::request;
use anyhow::Context;
use anyhow::Result;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

pub use codex_daemon_updates::check::INTERVAL;
use codex_daemon_updates::check::metadata;
use codex_daemon_updates::check::metadata::Cache;
use codex_daemon_updates::check::metadata::MetadataRecord;
use codex_daemon_updates::check::metadata::MetadataSource;

pub fn package_root() -> Result<PathBuf> {
    Ok(std::env::home_dir()
        .context("Cannot locate the home directory")?
        .join(".codex/packages/agoodkind"))
}

trait MetadataStore: Sized {
    fn load(path: &Path) -> Result<Self>;
    fn save(&self, path: &Path) -> Result<()>;
    fn cached(&self, now: SystemTime, manual: bool) -> Result<Option<Vec<u8>>>;
}

impl MetadataStore for MetadataRecord {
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
        match metadata::cached(self.attempted, self.retry_at, now, manual) {
            Cache::RetryAfter(delay) => {
                return Err(RequestFailure {
                    kind: "http",
                    status: self.status,
                    retry_after: Some(delay),
                    transient: true,
                }
                .into());
            }
            Cache::Refresh => return Ok(None),
            Cache::Reuse => {}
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
    let source = MetadataSource::classify(url, super::UPSTREAM);
    shared(
        &root,
        source.label(),
        url,
        manual,
        SystemTime::now,
        |etag| {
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
            source.validate(&body, super::TAG_PREFIX)?;
            Ok(Response::Fresh { body, etag })
        },
    )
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
    match MetadataRecord::load(&path) {
        Ok(previous) => {
            if previous.failure.is_none()
                && let Some(body) = previous.cached(clock(), manual)?
            {
                return Ok(body);
            }
        }
        Err(error) if error.is::<serde_json::Error>() => {}
        Err(error) => return Err(error),
    }
    let lock = open_lock_file(&root.join("metadata.lock"))?;
    lock.lock()?;
    // Read after locking. A competing process may have completed the request.
    let mut record = match MetadataRecord::load(&path) {
        Ok(record) => record,
        Err(error) if error.is::<serde_json::Error>() => {
            tracing::warn!(
                source,
                "Codex could not read cached release metadata. Checking the release source again."
            );
            MetadataRecord::default()
        }
        Err(error) => return Err(error),
    };
    let now = clock();
    if let Some(body) = record.cached(now, manual)? {
        return Ok(body);
    }
    let recovering = record.failure.is_some();
    record.begin(now);
    record.save(&path)?;
    tracing::debug!(source, manual, "Checking GitHub release metadata");
    let result = fetch(record.etag.as_deref()).and_then(|response| {
        match response {
            Response::Unchanged => record.confirm_unchanged()?,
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
