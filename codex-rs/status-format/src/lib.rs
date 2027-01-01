//! [ag] Compose the release notice and links for a session header.
pub mod providers;
#[cfg(test)]
mod tests;
pub mod updates;

pub use codex_release_policy::ForkNotice;
use ratatui::style::Color;
use ratatui::style::Style;
use ratatui::style::Stylize;
use ratatui::text::Span;

#[derive(Default)]
pub struct Palette {
    pub attention: Style,
    pub success: Style,
    pub failure: Style,
    pub accent: Color,
}

pub fn session_label(side: bool) -> &'static str {
    if side { "Side chat ID" } else { "Session" }
}

#[derive(Debug, Default, PartialEq)]
pub struct ForkStatus {
    pub upstream: Option<String>,
    pub latest: Option<String>,
    pub published: Option<String>,
    pub fork_published: Option<String>,
    pub checked: Option<String>,
    pub workflow: Option<String>,
    pub notice: ForkNotice,
    pub link: Option<(String, String)>,
}

pub trait NoticeStyle {
    fn message(&self) -> Span<'static>;
    fn styled(&self, palette: &Palette) -> Span<'static>;
}

impl NoticeStyle for ForkNotice {
    fn message(&self) -> Span<'static> {
        self.styled(&Palette::default())
    }

    fn styled(&self, palette: &Palette) -> Span<'static> {
        match self {
            Self::Checking => "Checking for updates…".dim(),
            Self::Outdated => Span::styled("Release information is out of date", palette.attention),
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
                palette.success,
            ),
            Self::Conflict(version) => Span::styled(
                format!("⚠ The next update (v{version}) requires manual conflict resolution"),
                palette.failure,
            ),
            Self::Blocked(version) => Span::styled(
                format!("⚠ GitHub failed to prepare the next update (v{version})"),
                palette.failure,
            ),
            Self::Stale => Span::styled(
                "⚠ The next update has not progressed in 6 hours",
                palette.attention,
            ),
            Self::InstallFailed(tag) => Span::styled(
                format!("⚠ Could not install the next update ({tag}) · See /status"),
                palette.failure,
            ),
            Self::CheckFailed(reason) => Span::styled(
                format!("Could not check for updates. {reason}"),
                palette.failure,
            ),
            Self::ConfigRejected(reason) => {
                Span::styled(format!("⚠ Update waiting. {reason}"), palette.attention)
            }
            Self::Unknown => Span::styled(
                "Could not check for the next update · See /status",
                palette.attention,
            ),
        }
    }
}

impl ForkStatus {
    // [ag] Link to the release list to show both active and queued builds.
    pub fn write_header(
        &self,
        palette: &Palette,
        emit: &mut dyn FnMut(Span<'static>, Option<&str>),
    ) {
        const RELEASE_RUNS: &str = "https://github.com/agoodkind/codex/actions/workflows/fork-release.yml?query=branch%3Amain+event%3Apush";

        let message = self.notice.styled(palette);
        // [ag] Link the update to its workflow and the version to its integration PR.
        let workflow = match self.notice {
            ForkNotice::Building(_) | ForkNotice::BuildingRevision(_) => Some(RELEASE_RUNS),
            ForkNotice::Blocked(_) | ForkNotice::Stale => self.workflow.as_deref(),
            _ => None,
        };
        let mut remaining: &str = &message.content;
        let anchor = match &self.notice {
            ForkNotice::BuildingRevision(Some(version)) => version.as_str(),
            _ => "update",
        };
        if let Some(url) = workflow
            && let Some((before, after)) = remaining.split_once(anchor)
        {
            emit(Span::styled(before.to_owned(), message.style), None);
            emit(anchor.to_owned().fg(palette.accent).underlined(), Some(url));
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
                emit(Span::styled(before.to_owned(), message.style), None);
                emit(anchor.fg(palette.accent).underlined(), Some(url));
                remaining = after;
            }
        }
        emit(Span::styled(remaining.to_owned(), message.style), None);
    }
}

pub struct FooterLayout {
    pub activity_before_previews: bool,
    pub approvals_before_input: bool,
    pub activity_before_composer: bool,
    pub move_command_popup_above_composer: bool,
    pub separator_flex: i32,
    pub content_flex: i32,
}

impl FooterLayout {
    pub fn resolve(
        activity: bool,
        approvals: bool,
        outgoing: bool,
        question_preview: bool,
        question_editor: bool,
        composer_gap_needs_separator: Option<bool>,
        inline_banner: bool,
    ) -> Self {
        let pending_input =
            outgoing || (question_preview && composer_gap_needs_separator.is_none());
        let inline_previews = approvals || outgoing || question_preview;
        Self {
            activity_before_previews: activity && (approvals || pending_input),
            approvals_before_input: approvals && pending_input,
            activity_before_composer: !inline_previews
                && activity
                && composer_gap_needs_separator.unwrap_or(true)
                && !question_editor,
            move_command_popup_above_composer: activity || inline_previews || inline_banner,
            separator_flex: i32::from(question_preview),
            content_flex: i32::from(!question_preview),
        }
    }
}

pub mod usage;

pub fn tab_titles(updates: bool, providers: bool) -> Vec<&'static str> {
    let mut titles = vec!["Overview", "Configuration", "Session"];
    if updates {
        titles.push("Updates");
    }
    if providers {
        titles.push("Providers");
    }
    titles
}

pub fn account_label(email: Option<&str>, plan: Option<&str>) -> String {
    match (email, plan) {
        (Some(email), Some(plan)) => format!("{email} ({plan})"),
        (Some(label), None) | (None, Some(label)) => label.to_owned(),
        (None, None) => "ChatGPT".to_owned(),
    }
}

pub fn session_header_indent(width: usize) -> &'static str {
    if width > 5 { "     " } else { "" }
}

pub enum SessionHeaderUpdate {
    Hidden,
    Restart,
    Release,
}

pub fn session_header_update(
    server_updating: bool,
    restart_notice: bool,
    release_status_available: bool,
) -> SessionHeaderUpdate {
    if server_updating || !release_status_available {
        SessionHeaderUpdate::Hidden
    } else if restart_notice {
        SessionHeaderUpdate::Restart
    } else {
        SessionHeaderUpdate::Release
    }
}

pub fn connected_server_version(
    connection_present: bool,
    active_version: Option<&str>,
) -> Option<String> {
    if connection_present {
        active_version.map(|version| format!("v{version}"))
    } else {
        None
    }
}
