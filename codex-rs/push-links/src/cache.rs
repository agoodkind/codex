//! [ag] Save each push separately from short-lived branch matches.
use super::Key;
use super::Review;
use super::github::Reply;
use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::path::PathBuf;
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize)]
struct Entry {
    expires: i64,
    review: Option<Review>,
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
        let tmp = NamedTempFile::new_in(file.parent().expect("cache directory"))?;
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
    if let Some(entry) = read(&snapshot).await? {
        return Ok(entry.review);
    }
    if !live {
        return Ok(None);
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
    let review = cached(root, branch, known, lookup, || {
        chrono::Utc::now().timestamp()
    })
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

pub(super) async fn cached<F: Future<Output = Result<Reply>> + Send>(
    root: &Path,
    branch: PathBuf,
    known: Option<&Review>,
    lookup: impl FnOnce() -> F + Send,
    now: impl Fn() -> i64,
) -> Result<Option<Review>> {
    let throttle = root.join("retry.json");
    let review = if let Some(review) = known.filter(|review| !review.title.is_empty()) {
        Some(review.clone())
    } else {
        if let Some(entry) = read(&branch).await?
            && entry.expires > now()
            && known.is_none_or(|pr| entry.review.as_ref().is_some_and(|r| r.url == pr.url))
        {
            return Ok(entry.review);
        }
        if read(&throttle)
            .await?
            .is_some_and(|entry| entry.expires > now())
        {
            return Ok(None);
        }
        match lookup().await? {
            Reply::Found(review) => review,
            Reply::Limited(until) => {
                save(
                    throttle,
                    Entry {
                        expires: until,
                        review: None,
                    },
                )
                .await?;
                return Ok(None);
            }
        }
    };
    let lifetime = if review.is_some() { 300 } else { 30 };
    save(
        branch,
        Entry {
            expires: now() + lifetime,
            review: review.clone(),
        },
    )
    .await?;
    Ok(review)
}
