//! [ag] Format the release decision for the CLI and terminal header.

use chrono::DateTime;
use chrono::Utc;
use codex_daemon_updates::RELEASES;
use codex_release_policy::ForkNotice;
pub use codex_release_policy::Health;
pub use codex_release_policy::Mode;
pub use codex_release_policy::State;
pub use codex_release_policy::release_outdated;
use codex_status_format::ForkStatus;
use codex_status_format::NoticeStyle;

pub mod publication;
#[cfg(test)]
mod tests;

const RUN_PREFIX: &str = "https://github.com/agoodkind/codex/actions/runs/";

pub trait HealthDisplay {
    fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus;
    fn display(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> String;
}

impl HealthDisplay for Health {
    fn banner(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> ForkStatus {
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

    fn display(&self, now: DateTime<Utc>, running: &str, mode: Mode) -> String {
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

pub enum CheckFailure {
    Lookup(String),
    Configuration(String),
    Installation(String),
}

pub fn failure_banner(previous: &ForkStatus, failure: CheckFailure) -> ForkStatus {
    let mut status = ForkStatus {
        latest: previous.latest.clone(),
        upstream: previous.upstream.clone(),
        published: previous.published.clone(),
        fork_published: previous.fork_published.clone(),
        checked: previous.checked.clone(),
        ..Default::default()
    };
    status.notice = match failure {
        CheckFailure::Lookup(message) => ForkNotice::CheckFailed(message),
        CheckFailure::Configuration(message) => ForkNotice::ConfigRejected(message),
        CheckFailure::Installation(tag) => {
            if status.latest.as_ref() != Some(&tag) {
                status.fork_published = None;
            }
            status.upstream = tag
                .strip_prefix('v')
                .and_then(codex_daemon_updates::fork_version)
                .map(|(base, _)| base.to_string());
            if status.upstream != previous.upstream {
                status.published = None;
            }
            status.latest = Some(tag.clone());
            ForkNotice::InstallFailed(tag)
        }
    };
    status
}

pub fn observations_outdated(
    status: &ForkStatus,
    versions: &codex_status_format::updates::Versions<'_>,
) -> bool {
    matches!(status.notice, ForkNotice::Outdated)
        || release_outdated(
            status.latest.as_deref(),
            [
                Some(versions.running),
                versions.current_server,
                versions.server,
                versions.successor,
                versions.cli,
            ]
            .into_iter()
            .flatten(),
        )
}

pub enum RecordedFailure<'a, Config> {
    Installation(&'a str),
    Configuration(&'a Config),
    Lookup(&'a str),
}

impl<'a, Config> RecordedFailure<'a, Config> {
    pub fn read(
        install_failed: Option<&'a str>,
        config_rejected: Option<&'a Config>,
        failure: Option<&'a str>,
    ) -> Option<Self> {
        install_failed
            .map(Self::Installation)
            .or_else(|| config_rejected.map(Self::Configuration))
            .or_else(|| failure.map(Self::Lookup))
    }
}

pub fn remaining_notice_time(
    deadline: std::time::Instant,
    now: std::time::Instant,
) -> Option<std::time::Duration> {
    (deadline > now).then(|| deadline.duration_since(now))
}
