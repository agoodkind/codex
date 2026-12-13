// [ag] Show CLI, server, and release details in the Updates tab.
use super::format::FieldFormatter;
use super::format::ReportRow;
use super::format::StatusTab;
use super::remote_connection::RemoteConnectionStatus;
use crate::history_cell::ForkStatus;
use crate::style::StatusTone;
use crate::style::accent_color;
use crate::style::status_style;
use crate::version::CODEX_CLI_VERSION;
use ratatui::style::Stylize;
use ratatui::text::Span;

fn server_version(connection: Option<&RemoteConnectionStatus>) -> Span<'static> {
    let Some(connection) = connection else {
        return "Not connected".dim();
    };
    let Some(version) = connection.version.as_deref() else {
        return "Unknown".dim();
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let base = version.split_once("+ag.").map_or(version, |(base, _)| base);
    if base == CODEX_CLI_VERSION {
        version.to_owned().into()
    } else {
        Span::styled(
            format!("{version} (differs from upstream base)"),
            status_style(StatusTone::Attention),
        )
    }
}

pub(super) fn tab(
    width: u16,
    status: &ForkStatus,
    connection: Option<&RemoteConnectionStatus>,
) -> StatusTab {
    let width = usize::from(width);
    let formatter = FieldFormatter::from_labels(["Background server"], width / 3, "  ");
    let heading = |title: &'static str| ReportRow {
        field: None,
        lines: vec![title.bold().into()],
    };
    let text = |label, value: Option<&str>| {
        formatter.row(label, vec![value.unwrap_or("Unknown").to_owned().into()])
    };
    let linked = |label, value: &str, url: String| {
        let mut row = formatter.row(
            label,
            vec![value.to_owned().fg(accent_color()).underlined()],
        );
        if let Some(field) = &mut row.field {
            field.url = Some(url);
        }
        row
    };

    let mut rows = vec![
        heading("Installed"),
        text("CLI", Some(crate::cli_version())),
        text("Upstream base", Some(CODEX_CLI_VERSION)),
        formatter.row("Background server", vec![server_version(connection)]),
        ReportRow::spacer(),
        heading("Latest releases"),
        match &status.upstream {
            Some(version) => linked(
                "OpenAI",
                version,
                format!("https://github.com/openai/codex/releases/tag/rust-v{version}"),
            ),
            None => text("OpenAI", None),
        },
        text("Published", status.published.as_deref()),
        match &status.latest {
            Some(tag) => linked(
                "Fork",
                tag.strip_prefix('v').unwrap_or(tag),
                format!("https://github.com/agoodkind/codex/releases/tag/{tag}"),
            ),
            None => text("Fork", None),
        },
        ReportRow::spacer(),
        heading("Integration"),
        formatter.row("Status", vec![status.notice.message()]),
    ];
    if let Some((label, url)) = &status.link {
        rows.push(linked("Pull request", label, url.clone()));
    }
    if let Some(url) = &status.workflow {
        rows.push(linked("Workflow", "View run", url.clone()));
    }
    rows.push(text("Last checked", status.checked.as_deref()));
    formatter.layout(rows, width, "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn ag_updates_compares_upstream_versions_and_links_release_and_integration_fields() {
        let mut server = RemoteConnectionStatus {
            address: "unix:///tmp/server.sock".into(),
            version: Some(format!("v{CODEX_CLI_VERSION}+ag.7")),
            is_local_daemon: true,
            is_managed_daemon: true,
        };
        let pr = "https://github.com/agoodkind/codex/pull/12";
        let run = "https://github.com/agoodkind/codex/actions/runs/10";
        let status = ForkStatus {
            notice: crate::history_cell::ForkNotice::Building("0.178.0".into()),
            upstream: Some("0.178.0".into()),
            latest: Some("v0.177.3+ag.3".into()),
            published: Some("Dec 12, 2026 at 10:04 AM PST".into()),
            checked: Some("Dec 12, 2026 at 10:06 AM PST".into()),
            link: Some(("PR #12".into(), pr.into())),
            workflow: Some(run.into()),
        };
        let updates = tab(80, &status, Some(&server));
        assert_eq!(
            updates.fields[2].1.value,
            format!("{CODEX_CLI_VERSION}+ag.7")
        );
        assert_eq!(
            updates
                .fields
                .iter()
                .find(|(_, field)| field.label == "Status")
                .unwrap()
                .1
                .value,
            "GitHub is building the next update (v0.178.0)"
        );
        let links = updates
            .lines
            .iter()
            .flat_map(|line| &line.hyperlinks)
            .map(|link| link.destination.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            links,
            [
                "https://github.com/openai/codex/releases/tag/rust-v0.178.0",
                "https://github.com/agoodkind/codex/releases/tag/v0.177.3+ag.3",
                pr,
                run,
            ]
        );
        server.version = Some("v0.1.0".into());
        assert!(
            tab(40, &status, Some(&server)).fields[2]
                .1
                .value
                .contains("differs")
        );
    }
}
