//! [ag] Save each push separately from short-lived branch matches.
use super::Key;
use super::Review;
use anyhow::Context;
use anyhow::Result;
use codex_push_policy::Cache;
use codex_push_policy::Entry;
use codex_push_policy::PushLookup;
use codex_push_policy::Reply;
use codex_push_policy::Slot;
use sha2::Digest;
use sha2::Sha256;
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use tempfile::NamedTempFile;

#[derive(serde::Deserialize, serde::Serialize)]
struct SavedEntry {
    #[serde(default)]
    version: u32,
    expires: i64,
    review: Option<Review>,
}

const VERSION: u32 = 1;

struct BranchCache {
    branch: PathBuf,
    retry: PathBuf,
}

impl BranchCache {
    fn path(&self, slot: Slot) -> &Path {
        match slot {
            Slot::Branch => &self.branch,
            Slot::Retry => &self.retry,
        }
    }
}

impl Cache for BranchCache {
    async fn read(&mut self, slot: Slot) -> Result<Option<Entry>> {
        match slot {
            Slot::Branch => read_match(&self.branch).await,
            // An unreadable deadline cannot authorize another GitHub request.
            Slot::Retry => read(&self.retry).await,
        }
    }

    async fn save(&mut self, slot: Slot, entry: Entry) -> Result<()> {
        save(self.path(slot).to_owned(), entry).await
    }
}

fn path(root: &Path, fields: &[&str]) -> PathBuf {
    let digest = Sha256::digest(fields.join("\0"));
    root.join(format!("{digest:x}.json"))
}

async fn read(path: &Path) -> Result<Option<Entry>> {
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let saved: SavedEntry = serde_json::from_slice(&bytes)?;
            anyhow::ensure!(saved.version <= VERSION, "Unsupported GitHub cache version");
            Ok(Some(Entry {
                expires: saved.expires,
                review: saved.review,
            }))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

async fn read_match(path: &Path) -> Result<Option<Entry>> {
    match read(path).await {
        Ok(Some(entry)) if entry.review.as_ref().is_some_and(|review| !review.valid()) => {}
        Err(error) if error.is::<serde_json::Error>() => {}
        result => return result,
    }
    tracing::warn!("Codex ignored an invalid cached GitHub pull request.");
    Ok(None)
}

async fn save(file: PathBuf, entry: Entry) -> Result<()> {
    tokio::task::spawn_blocking(move || -> Result<()> {
        let directory = file
            .parent()
            .context("Missing pull request cache directory")?;
        let tmp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(
            tmp.as_file(),
            &SavedEntry {
                version: VERSION,
                expires: entry.expires,
                review: entry.review,
            },
        )?;
        tmp.persist(file)?;
        Ok(())
    })
    .await?
}

pub(super) async fn resolve<F: Future<Output = Result<Reply>> + Send>(
    root: &Path,
    thread: &str,
    key: &Key,
    live: bool,
    known: Option<&Review>,
    lookup: impl FnOnce() -> F + Send,
) -> Result<Option<Review>> {
    let snapshot = path(root, &[thread, &key.call, &key.repo, &key.branch]);
    if let PushLookup::Stored(review) = PushLookup::select(read_match(&snapshot).await?, live) {
        return Ok(review);
    }
    tokio::fs::create_dir_all(root).await?;
    let branch = path(root, &[&key.repo, &key.branch]);
    let lock = branch.with_extension("lock");
    // Hold the lock across the request so other terminals reuse the result.
    let _guard = tokio::task::spawn_blocking(move || -> std::io::Result<File> {
        let file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock)?;
        file.lock()?;
        Ok(file)
    })
    .await??;
    let mut cache = BranchCache {
        branch,
        retry: root.join("retry.json"),
    };
    let review =
        codex_push_policy::resolve(&mut cache, known, lookup, || chrono::Utc::now().timestamp())
            .await?;
    if review.is_some() {
        save(
            snapshot,
            Entry {
                expires: i64::MAX,
                review: review.clone(),
            },
        )
        .await?;
    }
    Ok(review)
}
