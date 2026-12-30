//! [ag] Fork additions to `session`.

use super::*;
use crate::style::StatusTone;
use crate::style::status_style;

// [ag] Share the update message and its style between startup and /status.
#[derive(Debug, Default, PartialEq)]
pub(crate) enum ForkNotice {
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

#[derive(Debug, Default, PartialEq)]
pub(crate) struct ForkStatus {
    pub(crate) upstream: Option<String>,
    pub(crate) latest: Option<String>,
    pub(crate) published: Option<String>,
    pub(crate) fork_published: Option<String>,
    pub(crate) checked: Option<String>,
    pub(crate) workflow: Option<String>,
    pub(crate) notice: ForkNotice,
    pub(crate) link: Option<(String, String)>,
}

impl SessionInfoCell {
    // [ag] Refresh the existing header when this conversation changes servers.
    pub(crate) fn set_update_status(
        &mut self,
        status: crate::app_event_sender::HeaderUpdateStatus,
    ) {
        if let Some(header) = self
            .0
            .parts
            .iter_mut()
            .find_map(|cell| cell.as_any_mut().downcast_mut::<SessionHeaderHistoryCell>())
        {
            header.update_status = Some(status);
        }
    }
}

impl ForkNotice {
    pub(crate) fn message(&self) -> Span<'static> {
        match self {
            Self::Checking => "Checking for updates…".dim(),
            Self::Outdated => Span::styled(
                "Release information is out of date",
                status_style(StatusTone::Attention),
            ),
            Self::Current => "✓ Running the latest release".green().dim(),
            Self::Waiting(version) => {
                format!("The next update (v{version}) is waiting for automatic integration").dim()
            }
            Self::Testing(version) => {
                format!("GitHub is testing the next update (v{version})").dim()
            }
            Self::Building(version) => {
                format!("GitHub is building the next update (v{version})").dim()
            }
            Self::BuildingRevision(Some(version)) => format!("GitHub is building {version}").dim(),
            Self::BuildingRevision(None) => "GitHub is building the next update".dim(),
            Self::Available(tag) => format!("↑ Next update available · {tag}").blue(),
            Self::Ready(tag) => Span::styled(
                format!("✓ Next update installed ({tag}) · Applies on next launch"),
                status_style(StatusTone::Success),
            ),
            Self::Conflict(version) => Span::styled(
                format!("⚠ The next update (v{version}) requires manual conflict resolution"),
                status_style(StatusTone::Failure),
            ),
            Self::Blocked(version) => Span::styled(
                format!("⚠ GitHub failed to prepare the next update (v{version})"),
                status_style(StatusTone::Failure),
            ),
            Self::Stale => Span::styled(
                "⚠ The next update has not progressed in 6 hours",
                status_style(StatusTone::Attention),
            ),
            Self::InstallFailed(tag) => Span::styled(
                format!("⚠ Could not install the next update ({tag}) · See /status"),
                status_style(StatusTone::Failure),
            ),
            Self::CheckFailed(reason) => Span::styled(
                format!("Could not check for updates. {reason}"),
                status_style(StatusTone::Failure),
            ),
            Self::ConfigRejected(reason) => Span::styled(
                format!("⚠ Update waiting. {reason}"),
                status_style(StatusTone::Attention),
            ),
            Self::Unknown => Span::styled(
                "Could not check for the next update · See /status",
                status_style(StatusTone::Attention),
            ),
        }
    }
}

impl ForkStatus {
    // [ag] Link to the release list to show both active and queued builds.
    pub(in crate::history_cell) fn header_line(&self) -> HyperlinkLine {
        const RELEASE_RUNS: &str = "https://github.com/agoodkind/codex/actions/workflows/fork-release.yml?query=branch%3Amain+event%3Apush";

        let message = self.notice.message();
        // [ag] Link the update to its workflow and the version to its integration PR.
        let workflow = match self.notice {
            ForkNotice::Building(_) | ForkNotice::BuildingRevision(_) => Some(RELEASE_RUNS),
            ForkNotice::Blocked(_) | ForkNotice::Stale => self.workflow.as_deref(),
            _ => None,
        };
        let mut line = HyperlinkLine::default();
        let mut remaining: &str = &message.content;
        let anchor = match &self.notice {
            ForkNotice::BuildingRevision(Some(version)) => version.as_str(),
            _ => "update",
        };
        if let Some(url) = workflow
            && let Some((before, after)) = remaining.split_once(anchor)
        {
            line.push_span(Span::styled(before.to_owned(), message.style), None);
            line.push_span(anchor.to_owned().fg(accent_color()).underlined(), Some(url));
            remaining = after;
        }
        if let Some((_, url)) = &self.link {
            let anchor = self
                .upstream
                .as_ref()
                .map(|base| format!("v{base}"))
                .filter(|version| remaining.contains(version))
                .unwrap_or_else(|| "next update".to_owned());
            if let Some((before, after)) = remaining.split_once(&anchor) {
                line.push_span(Span::styled(before.to_owned(), message.style), None);
                line.push_span(anchor.fg(accent_color()).underlined(), Some(url));
                remaining = after;
            }
        }
        line.push_span(Span::styled(remaining.to_owned(), message.style), None);
        line
    }
}

impl SessionHeaderHistoryCell {
    // [ag] Read a single update message for each header render.
    pub(in crate::history_cell) fn update_line(&self) -> Option<HyperlinkLine> {
        // [ag] The server's update notice takes precedence over the CLI build status.
        if self
            .update_status
            .as_ref()
            .is_some_and(crate::app_event_sender::HeaderUpdateStatus::in_progress)
        {
            return None;
        }
        let status = self.fork_status.as_ref()?;
        // [ag] A pending CLI restart takes precedence over the build links.
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(crate::cli_restart::RestartNotice::Header(notice)) =
            crate::fork_update::restart_notice()
        {
            return Some(HyperlinkLine::new(notice.dim().into()));
        }
        Some(
            status
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .header_line(),
        )
    }
}
