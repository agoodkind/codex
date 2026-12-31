//! [ag] Interpret release metadata for the CLI and terminal update notices.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use codex_build_info::fork_version;
use codex_build_info::release_version;
use codex_daemon_updates::RELEASES;
use codex_daemon_updates::stable;
use codex_status_format::ForkNotice;
use codex_status_format::ForkStatus;
use semver::Version;
use serde::Deserialize;
use serde::Serialize;

pub mod publication;
#[cfg(test)]
mod tests;

const RUN_PREFIX: &str = "https://github.com/agoodkind/codex/actions/runs/";
const MAX_AGE: Duration = Duration::hours(6);

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Integrating,
    Blocked,
    Published,
}

#[derive(Deserialize, Serialize)]
pub struct Status {
    pub upstream: String,
    pub state: State,
    pub updated_at: DateTime<Utc>,
    pub detail: String,
    pub url: String,
    pub integration_pr: Option<u64>,
    pub run: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Health {
    pub checked: DateTime<Utc>,
    pub status: Status,
    pub latest: Option<String>,
    pub waiting_for: Option<String>,
    pub published_at: Option<DateTime<Utc>>,
    pub fork_published_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Inspect,
    Install,
    Startup,
}

// [ag] The CLI and daemon can install a release before every GitHub endpoint agrees.
pub fn release_outdated<'a>(
    latest: Option<&str>,
    versions: impl IntoIterator<Item = &'a str>,
) -> bool {
    let Some(published) = latest.and_then(fork_version) else {
        return false;
    };
    versions
        .into_iter()
        .filter_map(fork_version)
        .any(|version| version > published)
}

impl Health {
    pub fn from_status(bytes: &[u8], latest: &Version, now: DateTime<Utc>) -> Result<Self> {
        let status: Status = serde_json::from_slice(bytes).context("Invalid fork status")?;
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
            &integrating <= latest,
            "Fork status is ahead of OpenAI {latest}"
        );
        let waiting_for = (&integrating < latest).then(|| latest.to_string());
        Ok(Self {
            checked: now,
            status,
            latest: None,
            waiting_for,
            published_at: None,
            fork_published_at: None,
        })
    }

    pub fn upstream(&self) -> &str {
        self.waiting_for.as_deref().unwrap_or(&self.status.upstream)
    }

    // [ag] A manifest can appear before the workflow finishes updating its build status.
    fn notice(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkNotice {
        if release_outdated(self.latest.as_deref(), [running]) {
            return ForkNotice::Outdated;
        }
        let current = fork_version(running);
        let latest = self.latest.as_deref().and_then(fork_version);
        if let Some(tag) = &self.latest
            && latest > current
        {
            return match mode {
                Mode::Inspect => ForkNotice::Available(tag.clone()),
                Mode::Install | Mode::Startup => ForkNotice::Ready(tag.clone()),
            };
        }
        if let Some(version) = &self.waiting_for {
            if let Some((base, _)) = &latest
                && base.to_string() == *version
            {
                return ForkNotice::Current;
            }
            return ForkNotice::Waiting(version.clone());
        }
        let status = &self.status;
        let build = status
            .detail
            .strip_prefix("Building ")
            .and_then(|tag| fork_version(tag).map(|version| (tag, version)));
        if matches!(status.state, State::Integrating)
            && let Some((_, target)) = &build
            && let Some(known) = latest.as_ref().or(current.as_ref())
            && target <= known
        {
            return if latest.is_some() {
                ForkNotice::Current
            } else {
                ForkNotice::Outdated
            };
        }
        let base = release_version(running.strip_prefix('v').unwrap_or(running))
            .map(|(base, _)| base.to_string());
        match status.state {
            State::Blocked if status.detail.to_ascii_lowercase().contains("conflict") => {
                ForkNotice::Conflict(status.upstream.clone())
            }
            State::Blocked => ForkNotice::Blocked(status.upstream.clone()),
            State::Integrating if now - status.updated_at > MAX_AGE => ForkNotice::Stale,
            State::Integrating if status.url.contains("/pull/") => {
                ForkNotice::Testing(status.upstream.clone())
            }
            State::Integrating if base.as_deref() == Some(status.upstream.as_str()) => {
                ForkNotice::BuildingRevision(build.map(|(tag, _)| tag.to_owned()))
            }
            State::Integrating => ForkNotice::Building(status.upstream.clone()),
            State::Published if latest.is_some() => ForkNotice::Current,
            State::Published => ForkNotice::Unknown,
        }
    }

    pub fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus {
        let status = &self.status;
        let mut banner = ForkStatus {
            upstream: Some(self.upstream().to_owned()),
            latest: self.latest.clone(),
            published: self.published_at.map(publication::local_time),
            fork_published: self.fork_published_at.map(publication::local_time),
            checked: Some(publication::local_time(self.checked)),
            notice: self.notice(now, running, mode),
            ..Default::default()
        };
        if self.waiting_for.is_some() || matches!(banner.notice, ForkNotice::Outdated) {
            return banner;
        }
        // [ag] A superseded build can link to a different release.
        if !matches!(status.state, State::Published)
            && matches!(
                banner.notice,
                ForkNotice::Current | ForkNotice::Available(_) | ForkNotice::Ready(_)
            )
        {
            return banner;
        }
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

    pub fn display(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> String {
        let status = &self.status;
        let version = &status.upstream;
        let link = &status.url;
        match self.notice(now, running, mode) {
            ForkNotice::Waiting(upstream) => {
                format!("OpenAI v{upstream} · New release waiting to start integration")
            }
            ForkNotice::Blocked(_) | ForkNotice::Conflict(_) => format!(
                "Fork {running} is running. The update for {version} is blocked. {} {link}",
                status.detail
            ),
            ForkNotice::Stale => format!(
                "Fork {running} is running. Integration status for {version} is stale. Last update {}. {link}",
                status.updated_at
            ),
            ForkNotice::BuildingRevision(Some(tag)) => {
                format!("Fork {running} is running. GitHub is building {tag}. {link}")
            }
            ForkNotice::BuildingRevision(None)
            | ForkNotice::Building(_)
            | ForkNotice::Testing(_) => format!(
                "Fork {running} is running. The fork is integrating OpenAI {version}. {link}"
            ),
            ForkNotice::Current => format!("Fork {running} is current."),
            ForkNotice::Ready(tag) => {
                format!("Fork {running} is running. Fork {tag} is ready for the next launch.")
            }
            ForkNotice::Available(tag) => {
                format!("Fork {running} is running. Fork {tag} is available. {RELEASES}/tag/{tag}")
            }
            notice => format!(
                "Fork {running} is running. {}. Last check {}.",
                notice.message().content,
                self.checked
            ),
        }
    }
}
