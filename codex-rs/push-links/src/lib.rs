//! [ag] Match a GitHub push to one pull request and reuse the result on replay.

use anyhow::Result;
use codex_command_results::Review;
use codex_http_client::HttpClientFactory;
use std::path::Path;

mod cache;
mod github;
#[cfg(test)]
mod tests;

#[derive(Clone, Eq, PartialEq, Hash)]
pub struct Key {
    pub call: String,
    pub repo: String,
    pub branch: String,
}

impl Key {
    pub async fn resolve(
        &self,
        root: &Path,
        thread: &str,
        live: bool,
        known: Option<&Review>,
        factory: &HttpClientFactory,
    ) -> Result<Option<Review>> {
        cache::resolve(root, thread, self, live, known, || {
            github::lookup(factory, self)
        })
        .await
    }
}
