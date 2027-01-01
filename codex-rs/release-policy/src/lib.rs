//! [ag] Select release notices from the running version, published build and integration state.

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use chrono::DateTime;
use chrono::Duration;
use chrono::Utc;
use codex_build_info::fork_version;
use codex_build_info::release_version;
use codex_daemon_updates::stable;
use semver::Version;
use serde::Deserialize;
use serde::Serialize;

#[cfg(test)]
mod tests;

const MAX_AGE: Duration = Duration::hours(6);

#[derive(Debug, Default, PartialEq)]
pub enum ForkNotice {
    #[default]
    Checking,
    Current,
    Waiting(String),
    Testing(String),
    Building(String),
    BuildingRevision(Option<String>),
    Outdated,
    Available(String),
    Ready(String),
    Conflict(String),
    Blocked(String),
    Stale,
    InstallFailed(String),
    CheckFailed(String),
    ConfigRejected(String),
    Unknown,
}

impl ForkNotice {
    pub fn is_local_result(&self) -> bool {
        matches!(
            self,
            Self::InstallFailed(_)
                | Self::ConfigRejected(_)
                | Self::CheckFailed(_)
                | Self::Unknown
                | Self::Outdated
                | Self::Ready(_)
        )
    }
}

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
    pub fn notice(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkNotice {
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
}

#[derive(Debug, PartialEq, Eq)]
pub enum Installation {
    SelectedIsNewer,
    AlreadyInstalled,
    Install,
}

pub fn qualifies_for_installation(
    mode: Mode,
    target: &(Version, u64),
    running: &(Version, u64),
) -> bool {
    mode != Mode::Inspect && target >= running
}

pub fn installation(
    target: &(Version, u64),
    selected: Option<&(Version, u64)>,
    executable_exists: impl FnOnce() -> bool,
) -> Installation {
    if selected.is_some_and(|version| version > target) {
        Installation::SelectedIsNewer
    } else if selected == Some(target) && executable_exists() {
        Installation::AlreadyInstalled
    } else {
        Installation::Install
    }
}

impl Mode {
    pub fn startup(selected_executable: bool, version_matches: bool) -> Self {
        if selected_executable && version_matches {
            Self::Startup
        } else {
            Self::Inspect
        }
    }
}

pub fn fresh(checked: DateTime<Utc>, now: DateTime<Utc>, interval: Duration) -> bool {
    checked <= now && now - checked < interval
}

pub fn obsolete_package(
    selected_path: bool,
    package: &(Version, u64),
    running: &(Version, u64),
) -> bool {
    !selected_path && package < running
}
