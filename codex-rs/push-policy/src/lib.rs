//! [ag] Decide when a push can reuse a known review or request a fresh lookup.

use anyhow::Result;
use serde::Deserialize;
use serde::Serialize;

#[cfg(test)]
mod tests;

const MATCH_SECONDS: i64 = 300;
const MISS_SECONDS: i64 = 30;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub url: String,
    pub title: String,
}

impl Review {
    pub fn supplements(&self, known: Option<&Self>) -> bool {
        known.is_none_or(|known| known.url == self.url && known.title.is_empty())
    }

    pub fn valid(&self) -> bool {
        let Some(path) = self.url.strip_prefix("https://github.com/") else {
            return false;
        };
        let pieces = path.split('/').collect::<Vec<_>>();
        let [owner, repo, "pull", number] = pieces.as_slice() else {
            return false;
        };
        [owner, repo].into_iter().all(|s| {
            !matches!(*s, "" | "." | "..")
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        }) && number.parse::<u64>().is_ok_and(|n| n > 0)
            && !self.title.trim().is_empty()
    }

    pub fn number(&self) -> &str {
        self.url
            .rsplit_once('/')
            .map_or(&self.url, |(_, number)| number)
    }
}

#[derive(Debug, PartialEq)]
pub enum Reply {
    Found(Option<Review>),
    Limited(i64),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub expires: i64,
    pub review: Option<Review>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PushLookup {
    Stored(Option<Review>),
    Live,
}

impl PushLookup {
    pub fn select(snapshot: Option<Entry>, live: bool) -> Self {
        match snapshot {
            Some(entry) => Self::Stored(entry.review),
            None if live => Self::Live,
            None => Self::Stored(None),
        }
    }
}

pub enum Slot {
    Branch,
    Retry,
}

/// The caller owns the branch lock. All branches share the retry deadline.
pub trait Cache: Send {
    fn read(&mut self, slot: Slot) -> impl Future<Output = Result<Option<Entry>>> + Send;
    fn save(&mut self, slot: Slot, entry: Entry) -> impl Future<Output = Result<()>> + Send;
}

pub async fn resolve<F: Future<Output = Result<Reply>> + Send>(
    cache: &mut impl Cache,
    known: Option<&Review>,
    lookup: impl FnOnce() -> F + Send,
    now: impl Fn() -> i64,
) -> Result<Option<Review>> {
    let review = if let Some(review) = known.filter(|review| !review.title.is_empty()) {
        Some(review.clone())
    } else {
        if let Some(entry) = cache.read(Slot::Branch).await?
            && entry.expires > now()
            && known.is_none_or(|pr| entry.review.as_ref().is_some_and(|r| r.url == pr.url))
        {
            return Ok(entry.review);
        }
        if cache
            .read(Slot::Retry)
            .await?
            .is_some_and(|entry| entry.expires > now())
        {
            return Ok(None);
        }
        match lookup().await? {
            Reply::Found(review) => review,
            Reply::Limited(until) => {
                cache
                    .save(
                        Slot::Retry,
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
    let lifetime = if review.is_some() {
        MATCH_SECONDS
    } else {
        MISS_SECONDS
    };
    cache
        .save(
            Slot::Branch,
            Entry {
                expires: now() + lifetime,
                review: review.clone(),
            },
        )
        .await?;
    Ok(review)
}
