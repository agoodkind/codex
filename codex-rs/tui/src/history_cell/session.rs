//! Session headers, onboarding guidance, and transcript cards.

use super::*;
use crate::line_truncation::line_width;
use crate::line_truncation::truncate_line_with_ellipsis_if_overflow;
// [ag] Style the shared fork status in the session header.
use crate::style::StatusTone;
use crate::style::accent_color;
use crate::style::status_style;
use crate::width::display_width;
use std::sync::Arc;
use std::sync::RwLock;

/// Render `lines` inside a border whose inner width is at least `inner_width`.
///
/// This is useful when callers have already clamped their content to a
/// specific width and want the border math centralized here instead of
/// duplicating padding logic in the TUI widgets themselves.
pub(crate) fn with_border_with_inner_width(
    lines: Vec<Line<'static>>,
    inner_width: usize,
) -> Vec<Line<'static>> {
    let max_line_width = lines.iter().map(line_width).max().unwrap_or(0);
    let content_width = inner_width.max(max_line_width);

    let mut out = Vec::with_capacity(lines.len() + 2);
    let border_inner_width = content_width + 2;
    out.push(vec![format!("╭{}╮", "─".repeat(border_inner_width)).dim()].into());

    for line in lines.into_iter() {
        let used_width = line_width(&line);
        let span_count = line.spans.len();
        let mut spans: Vec<Span<'static>> = Vec::with_capacity(span_count + 4);
        spans.push(Span::from("│ ").dim());
        spans.extend(line);
        if used_width < content_width {
            spans.push(Span::from(" ".repeat(content_width - used_width)).dim());
        }
        spans.push(Span::from(" │").dim());
        out.push(Line::from(spans));
    }

    out.push(vec![format!("╰{}╯", "─".repeat(border_inner_width)).dim()].into());

    out
}

/// Brand title shared by the session header and the status card; each owns its own indentation.
pub(crate) fn codex_title(version: &str) -> Vec<Span<'static>> {
    vec![
        ">_ ".fg(accent_color()),
        "OpenAI Codex".bold(),
        format!(" (v{version})").dim(),
    ]
}

#[derive(Debug)]
struct TooltipHistoryCell {
    tip: String,
    cwd: PathBuf,
}

impl TooltipHistoryCell {
    fn new(tip: String, cwd: &Path) -> Self {
        Self {
            tip,
            cwd: cwd.to_path_buf(),
        }
    }
}

impl HistoryCell for TooltipHistoryCell {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        let indent = "  ";
        let indent_width = display_width(indent);
        let wrap_width = usize::from(width.max(1))
            .saturating_sub(indent_width)
            .max(1);
        let lines = crate::tooltips::render_tooltip_lines(&self.tip, wrap_width, &self.cwd);

        prefix_hyperlink_lines(lines, indent.into(), indent.into())
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        vec![Line::from(format!("Tip: {}", self.tip))]
    }
}

/// Startup metadata, including prior-session summaries and available usage resets.
#[derive(Debug)]
pub(crate) struct SessionNoticeCell(pub(crate) PlainHistoryCell);

impl HistoryCell for SessionNoticeCell {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.0.display_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.0.raw_lines()
    }
}

/// Fork lineage that stays with the session header when older history is prepended.
#[derive(Debug)]
pub(crate) struct ForkedThreadHistoryCell(pub(crate) PlainHistoryCell);

impl HistoryCell for ForkedThreadHistoryCell {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.0.display_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.0.raw_lines()
    }
}

#[derive(Debug)]
pub struct SessionInfoCell(CompositeHistoryCell);

/// Fullscreen transcript presentation omits tips; scrollback retains the original cells.
pub(crate) fn fullscreen_session_lines(
    cell: &dyn HistoryCell,
    width: u16,
    detailed: bool,
    mode: HistoryRenderMode,
) -> Vec<HyperlinkLine> {
    if let Some(info) = cell.as_any().downcast_ref::<SessionInfoCell>() {
        let mut lines = Vec::new();
        for part in &info.0.parts {
            if part.as_any().is::<TooltipHistoryCell>() {
                continue;
            }
            let part_lines = fullscreen_session_lines(part.as_ref(), width, detailed, mode);
            if !part_lines.is_empty() {
                if !lines.is_empty() {
                    lines.push(HyperlinkLine::from(""));
                }
                lines.extend(part_lines);
            }
        }
        lines
    } else if detailed || mode == HistoryRenderMode::Rich {
        cell.retained_hyperlink_lines(width, detailed)
    } else {
        cell.display_hyperlink_lines_for_mode(width, mode)
    }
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

impl HistoryCell for SessionInfoCell {
    // [ag] Recompute the session height when the update notice wraps.
    fn has_stable_transcript_height(&self) -> bool {
        self.0
            .parts
            .iter()
            .all(|part| part.has_stable_transcript_height())
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.0.compact_hyperlink_lines(width)
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.0.display_lines(width)
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.0.display_hyperlink_lines(width)
    }

    fn desired_height(&self, width: u16) -> u16 {
        self.0.desired_height(width)
    }

    fn transcript_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.0.transcript_lines(width)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.0.transcript_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.0.raw_lines()
    }
}

/// Session-level cells that stay ahead of every loaded transcript page.
pub(crate) fn is_session_history_prefix_cell(cell: &dyn HistoryCell) -> bool {
    cell.as_any().is::<SessionInfoCell>()
        || cell.as_any().is::<SessionHeaderHistoryCell>()
        || cell.as_any().is::<ForkedThreadHistoryCell>()
}

#[expect(
    clippy::too_many_arguments,
    reason = "keep local preferences separate while the legacy Config parameter is still required"
)]
pub(crate) fn new_session_info(
    config: &Config,
    local_settings: &crate::local_settings::LocalSettings,
    requested_model: &str,
    model_display_name: &str,
    session: &ThreadSessionState,
    is_first_event: bool,
    tooltip_override: Option<String>,
    auth_plan: Option<PlanType>,
) -> SessionInfoCell {
    // Header rendered as history (so it appears at the very top).
    let header = SessionHeaderHistoryCell::new(
        model_display_name.to_string(),
        session.reasoning_effort.clone(),
        session.cwd.to_path_buf(),
        // [ag] Include the fork revision in the session title.
        codex_build_info::runtime_version(),
    )
    .with_yolo_mode(has_yolo_permissions(
        session.approval_policy,
        &session.permission_profile,
    ));
    let mut parts: Vec<Box<dyn HistoryCell>> = vec![Box::new(header)];

    if !is_first_event {
        if local_settings.tui.show_tooltips
            && let Some(tooltips) = tooltip_override
                .or_else(|| tooltips::get_tooltip(auth_plan, &local_settings.tui.keymap))
                .map(|tip| TooltipHistoryCell::new(tip, &config.cwd))
        {
            parts.push(Box::new(tooltips));
        }
        if requested_model != session.model.as_str() {
            let lines = vec![
                "model changed:".magenta().bold().into(),
                format!("requested: {requested_model}").into(),
                format!("used: {}", session.model).into(),
            ];
            parts.push(Box::new(PlainHistoryCell { lines }));
        }
    }

    SessionInfoCell(CompositeHistoryCell { parts })
}

/// Live guidance for the first session. Keep it out of terminal scrollback.
pub(crate) fn getting_started() -> PlainHistoryCell {
    PlainHistoryCell::new(vec![
        "  To get started, describe a task or try one of these commands:"
            .dim()
            .into(),
        Line::from(""),
        Line::from(vec![
            "  ".into(),
            "/init".into(),
            " - create an AGENTS.md file with instructions for Codex".dim(),
        ]),
        Line::from(vec![
            "  ".into(),
            "/status".into(),
            " - show current session configuration".dim(),
        ]),
        Line::from(vec![
            "  ".into(),
            "/permissions".into(),
            " - choose what Codex is allowed to do".dim(),
        ]),
        Line::from(vec![
            "  ".into(),
            "/model".into(),
            " - choose what model and reasoning effort to use".dim(),
        ]),
        Line::from(vec![
            "  ".into(),
            "/review".into(),
            " - review any changes and find issues".dim(),
        ]),
    ])
}

pub(crate) fn is_yolo_mode(config: &Config) -> bool {
    has_yolo_permissions(
        AskForApproval::from(config.permissions.approval_policy.value()),
        &config.permissions.effective_permission_profile(),
    )
}

pub(crate) fn has_yolo_permissions(
    approval_policy: AskForApproval,
    permission_profile: &PermissionProfile,
) -> bool {
    approval_policy == AskForApproval::Never
        && matches!(
            permission_profile,
            PermissionProfile::Disabled
                | PermissionProfile::Managed {
                    file_system: ManagedFileSystemPermissions::Unrestricted,
                    network: NetworkSandboxPolicy::Enabled,
                }
        )
}
/// The fresh terminal header marks the start of visible scrollback after Ctrl+L.
/// It has no transcript representation because the original session header is still retained.
#[derive(Debug)]
pub(crate) struct ClearScreenHeader(pub(crate) SessionHeaderHistoryCell);

impl HistoryCell for ClearScreenHeader {
    // [ag] Keep the integration PR link after clearing the screen.
    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.0.display_hyperlink_lines(width)
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.0.display_lines(width)
    }

    fn live_raw_lines(&self) -> Vec<Line<'static>> {
        self.0.raw_lines()
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        Vec::new()
    }

    fn transcript_lines(&self, _width: u16) -> Vec<Line<'static>> {
        Vec::new()
    }
}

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

impl ForkStatus {
    // [ag] Link to the release list to show both active and queued builds.
    fn header_line(&self) -> HyperlinkLine {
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

/// Session banner with a model label already resolved for presentation by its caller.
#[derive(Debug)]
pub(crate) struct SessionHeaderHistoryCell {
    // [ag] Read the latest fork status when rendering the title.
    pub(crate) update_status: Option<crate::app_event_sender::HeaderUpdateStatus>,
    pub(crate) fork_status: Option<Arc<RwLock<ForkStatus>>>,
    version: &'static str,
    model: String,
    reasoning_effort: Option<ReasoningEffortConfig>,
    directory: PathBuf,
    yolo_mode: bool,
}

impl SessionHeaderHistoryCell {
    pub(crate) fn new(
        model: String,
        reasoning_effort: Option<ReasoningEffortConfig>,
        directory: PathBuf,
        version: &'static str,
    ) -> Self {
        Self {
            update_status: None,
            // [ag] Attach the live update check for fork releases.
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            fork_status: (crate::uses_fork_updates()
                && version == codex_build_info::runtime_version())
            .then(crate::fork_update::banner),
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            fork_status: None,
            version,
            model,
            reasoning_effort,
            directory,
            yolo_mode: false,
        }
    }

    // [ag] Read a single update message for each header render.
    fn update_line(&self) -> Option<HyperlinkLine> {
        // [ag] The server's update notice takes precedence over the CLI build status.
        if self
            .update_status
            .as_ref()
            .is_some_and(|status| status.in_progress())
        {
            return None;
        }
        let status = self.fork_status.as_ref()?;
        // [ag] A pending CLI restart takes precedence over the build links.
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Some(notice) = crate::fork_update::restart_notice() {
            return Some(HyperlinkLine::new(notice.dim().into()));
        }
        Some(
            status
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .header_line(),
        )
    }

    pub(crate) fn with_yolo_mode(mut self, yolo_mode: bool) -> Self {
        self.yolo_mode = yolo_mode;
        self
    }

    fn format_directory(&self, max_width: Option<usize>) -> String {
        Self::format_directory_inner(&self.directory, max_width)
    }

    pub(crate) fn format_directory_inner(directory: &Path, max_width: Option<usize>) -> String {
        let formatted = if let Some(rel) = relativize_to_home(directory) {
            if rel.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~{}{}", std::path::MAIN_SEPARATOR, rel.display())
            }
        } else {
            directory.display().to_string()
        };

        if let Some(max_width) = max_width {
            if max_width == 0 {
                return String::new();
            }
            if display_width(formatted.as_str()) > max_width {
                return crate::text_formatting::center_truncate_path(&formatted, max_width);
            }
        }

        formatted
    }

    fn reasoning_label(&self) -> Option<&str> {
        self.reasoning_effort
            .as_ref()
            .map(ReasoningEffortConfig::as_str)
    }
}

impl HistoryCell for SessionHeaderHistoryCell {
    // [ag] Allow the header height to change after the update check.
    fn has_stable_transcript_height(&self) -> bool {
        self.fork_status.is_none()
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        let width = usize::from(width);
        let mut title = vec!["  ".into()];
        title.extend(codex_title(self.version));
        // [ag] Wrap the update on its own line and preserve the link on narrow screens.
        let title = Line::from(title);
        let titles = if let Some(update) = self.update_line() {
            let indent = if width > 5 { "     " } else { "" };
            crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines(
                &[HyperlinkLine::new(title), update],
                RtOptions::new(width.max(1)).subsequent_indent(indent.into()),
            )
        } else {
            vec![HyperlinkLine::new(truncate_line_with_ellipsis_if_overflow(
                title, width,
            ))]
        };
        let mut lines = vec![Line::from(vec![
            "     ".into(),
            self.format_directory(Some(width.saturating_sub(/*rhs*/ 5)))
                .dim(),
        ])];
        if self.yolo_mode {
            lines.push(Line::from(vec![
                "  permissions: ".dim(),
                "YOLO mode".magenta().bold(),
            ]));
        }
        // [ag] Place all title lines above the working directory.
        std::iter::once(HyperlinkLine::from(""))
            .chain(titles)
            .chain(lines.into_iter().map(|line| {
                HyperlinkLine::new(truncate_line_with_ellipsis_if_overflow(line, width))
            }))
            .collect()
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        // [ag] Include the update notice in plain text transcripts.
        let mut lines = vec![Line::from(format!("OpenAI Codex (v{})", self.version))];
        if let Some(update) = self.update_line() {
            lines.push(Line::from(update.line.to_string()));
        }
        lines.extend([
            Line::from(format!(
                "model: {}{}",
                self.model,
                self.reasoning_label()
                    .map(|reasoning| format!(" {reasoning}"))
                    .unwrap_or_default()
            )),
            Line::from(format!(
                "directory: {}",
                self.format_directory(/*max_width*/ None)
            )),
        ]);
        if self.yolo_mode {
            lines.push(Line::from("permissions: YOLO mode"));
        }
        lines
    }
}

#[cfg(test)]
#[path = "session_transcript_tests.rs"]
mod transcript_tests;
