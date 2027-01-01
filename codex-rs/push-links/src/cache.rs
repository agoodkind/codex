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
        read(self.path(slot)).await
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
            let entry: Entry = serde_json::from_slice(&bytes)?;
            if let Some(review) = &entry.review {
                anyhow::ensure!(review.valid(), "Invalid cached GitHub pull request");
            }
            Ok(Some(entry))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

async fn save(file: PathBuf, entry: Entry) -> Result<()> {
    tokio::task::spawn_blocking(move || -> Result<()> {
        let directory = file
            .parent()
            .context("Missing pull request cache directory")?;
        let tmp = NamedTempFile::new_in(directory)?;
        serde_json::to_writer(tmp.as_file(), &entry)?;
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
    if let PushLookup::Stored(review) = PushLookup::select(read(&snapshot).await?, live) {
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
