//! [ag] Build the Updates tab from installed and running versions.
use super::ForkNotice;
use super::ForkStatus;
use super::NoticeStyle;
use super::Palette;
use codex_build_info::UPSTREAM_VERSION;
use ratatui::style::Stylize;
use ratatui::text::Span;

pub struct Versions<'a> {
    pub running: &'a str,
    pub connected: bool,
    pub current_server: Option<&'a str>,
    pub server: Option<&'a str>,
    pub successor: Option<&'a str>,
    pub cli: Option<&'a str>,
    pub last_upgrade: Option<&'a str>,
}

pub enum Row {
    Heading(&'static str),
    Spacer,
    Field {
        label: &'static str,
        id: &'static str,
        value: Span<'static>,
        continuation: Option<String>,
        url: Option<String>,
    },
}

fn server_version(versions: &Versions<'_>, palette: &Palette) -> Span<'static> {
    if !versions.connected {
        return "Not connected".dim();
    }
    let Some(version) = versions.current_server else {
        return "Unknown".dim();
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let same_base = version == UPSTREAM_VERSION
        || codex_build_info::fork_version(version)
            .is_some_and(|(base, _)| base.to_string() == UPSTREAM_VERSION);
    if same_base {
        version.to_owned().into()
    } else {
        Span::styled(
            format!("{version} (differs from upstream base)"),
            palette.attention,
        )
    }
}

pub fn rows(
    status: &ForkStatus,
    versions: &Versions<'_>,
    outdated: bool,
    palette: &Palette,
) -> Vec<Row> {
    let text = |label, value: Option<&str>| Row::Field {
        label,
        id: label,
        value: value.unwrap_or("Unknown").to_owned().into(),
        continuation: None,
        url: None,
    };
    let linked = |label, value: &str, url: String| Row::Field {
        label,
        id: label,
        value: value.to_owned().fg(palette.accent).underlined(),
        continuation: None,
        url: Some(url),
    };
    let (installed, successor) = match (versions.server, versions.successor) {
        (Some(current), Some(next)) => (
            format!("{current} (current)"),
            Some(format!("{next} (taking over)")),
        ),
        _ => (versions.server.unwrap_or("Unknown").to_owned(), None),
    };
    let mut rows = vec![
        Row::Heading("Upstream"),
        text("Base version", Some(UPSTREAM_VERSION)),
        Row::Spacer,
        Row::Heading("This session"),
        Row::Field {
            label: "Background server",
            id: "Background server",
            value: server_version(versions, palette),
            continuation: None,
            url: None,
        },
        text("CLI", Some(versions.running)),
        Row::Spacer,
        Row::Heading("Installed"),
        Row::Field {
            label: "Background server",
            id: "Installed server",
            value: installed.into(),
            continuation: successor,
            url: None,
        },
        Row::Field {
            label: "CLI",
            id: "Installed CLI",
            value: versions.cli.unwrap_or("Unknown").to_owned().into(),
            continuation: None,
            url: None,
        },
    ];
    if let Some(outcome) = versions.last_upgrade {
        rows.push(text("Last server update", Some(outcome)));
    }
    rows.extend([
        Row::Spacer,
        Row::Heading("Latest releases"),
        match &status.upstream {
            Some(version) => linked(
                "OpenAI",
                version,
                format!("https://github.com/openai/codex/releases/tag/rust-v{version}"),
            ),
            None => text("OpenAI", None),
        },
        text("OpenAI published", status.published.as_deref()),
        match status.latest.as_ref().filter(|_| !outdated) {
            Some(tag) => linked(
                "Fork",
                tag.strip_prefix('v').unwrap_or(tag),
                format!("https://github.com/agoodkind/codex/releases/tag/{tag}"),
            ),
            None => text("Fork", None),
        },
        text(
            "Fork published",
            status.fork_published.as_deref().filter(|_| !outdated),
        ),
        Row::Spacer,
        Row::Heading("Integration"),
        Row::Field {
            label: "Status",
            id: "Status",
            value: if outdated
                && !matches!(
                    status.notice,
                    ForkNotice::Checking
                        | ForkNotice::CheckFailed(_)
                        | ForkNotice::ConfigRejected(_)
                ) {
                ForkNotice::Outdated.styled(palette)
            } else {
                status.notice.styled(palette)
            },
            continuation: None,
            url: None,
        },
    ]);
    if let Some((label, url)) = status.link.as_ref().filter(|_| !outdated) {
        rows.push(linked("Pull request", label, url.clone()));
    }
    if let Some(url) = status.workflow.as_ref().filter(|_| !outdated) {
        rows.push(linked("Workflow", "View run", url.clone()));
    }
    rows.push(text("Last checked", status.checked.as_deref()));

    rows
}
