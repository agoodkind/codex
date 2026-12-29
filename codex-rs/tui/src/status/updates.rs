// [ag] Show CLI, server, and release details in the Updates tab.
use super::format::FieldFormatter;
use super::format::ReportRow;
use super::format::StatusFieldId;
use super::format::StatusTab;
use super::remote_connection::RemoteConnectionStatus;
use crate::history_cell::ForkStatus;
use crate::style::StatusTone;
use crate::style::accent_color;
use crate::style::status_style;
use codex_build_info::UPSTREAM_VERSION;
use ratatui::style::Stylize;
use ratatui::text::Span;

#[derive(Debug, Default, PartialEq)]
pub(super) struct Versions {
    pub(super) connection: Option<RemoteConnectionStatus>,
    server: Option<String>,
    successor: Option<String>,
    cli: Option<String>,
    last_upgrade: Option<String>,
}

impl Versions {
    pub(super) fn read(home: &std::path::Path, connection: Option<RemoteConnectionStatus>) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        {
            let (server, successor) =
                match codex_app_server_daemon::fork_release::installed_daemon_versions(home) {
                    Ok((selected, next)) => (Some(selected), next),
                    Err(error) => {
                        tracing::debug!(%error, "Cannot read installed daemon versions");
                        (None, None)
                    }
                };
            let cli = crate::fork_update::installed_cli_version()
                .inspect_err(|error| {
                    tracing::debug!(%error, "Cannot read installed CLI version");
                })
                .ok();
            let last_upgrade = match codex_app_server_daemon::fork_release::last_upgrade(home) {
                Ok(outcome) => outcome,
                Err(error) => Some(format!("Cannot show the last server update. {error:#}")),
            };
            Self {
                connection,
                server,
                successor,
                cli,
                last_upgrade,
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = home;
            Self {
                connection,
                ..Default::default()
            }
        }
    }
}

fn server_version(connection: Option<&RemoteConnectionStatus>) -> Span<'static> {
    let Some(connection) = connection else {
        return "Not connected".dim();
    };
    let Some(version) = connection.version.as_deref() else {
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
            status_style(StatusTone::Attention),
        )
    }
}

pub(super) fn tab(
    width: u16,
    status: &ForkStatus,
    versions: &Versions,
    running: &str,
) -> StatusTab {
    let connection = versions.connection.as_ref();
    let server = connection.and_then(|c| c.version.as_deref());
    let outdated = matches!(status.notice, crate::history_cell::ForkNotice::Outdated)
        || crate::fork_update::release_outdated(
            status.latest.as_deref(),
            [
                Some(running),
                server,
                versions.server.as_deref(),
                versions.successor.as_deref(),
                versions.cli.as_deref(),
            ]
            .into_iter()
            .flatten(),
        );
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

    let mut installed = text("Background server", versions.server.as_deref());
    if let Some(field) = &mut installed.field {
        field.id = StatusFieldId::Named("Installed server");
        if let (Some(current), Some(next)) = (&versions.server, &versions.successor) {
            let current = format!("{current} (current)");
            let next = format!("{next} (taking over)");
            field.value = format!("{current}\n{next}");
            installed.lines = vec![
                formatter
                    .full_spans("Background server", vec![current.into()])
                    .into(),
                formatter.continuation(vec![next.into()]),
            ];
        }
    }
    let mut installed_cli = text("CLI", versions.cli.as_deref());
    if let Some(field) = &mut installed_cli.field {
        field.id = StatusFieldId::Named("Installed CLI");
    }
    let mut rows = vec![
        heading("Upstream"),
        text("Base version", Some(UPSTREAM_VERSION)),
        ReportRow::spacer(),
        heading("This session"),
        formatter.row("Background server", vec![server_version(connection)]),
        text("CLI", Some(running)),
        ReportRow::spacer(),
        heading("Installed"),
        installed,
        installed_cli,
    ];
    if let Some(outcome) = versions.last_upgrade.as_deref() {
        rows.push(text("Last server update", Some(outcome)));
    }
    rows.extend([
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
        ReportRow::spacer(),
        heading("Integration"),
        formatter.row(
            "Status",
            vec![if outdated
                && !matches!(
                    status.notice,
                    crate::history_cell::ForkNotice::Checking
                        | crate::history_cell::ForkNotice::CheckFailed(_)
                        | crate::history_cell::ForkNotice::ConfigRejected(_)
                ) {
                crate::history_cell::ForkNotice::Outdated.message()
            } else {
                status.notice.message()
            }],
        ),
    ]);
    if let Some((label, url)) = status.link.as_ref().filter(|_| !outdated) {
        rows.push(linked("Pull request", label, url.clone()));
    }
    if let Some(url) = status.workflow.as_ref().filter(|_| !outdated) {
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
    fn ag_updates_distinguishes_running_and_installed_versions() {
        let version = |revision| format!("{UPSTREAM_VERSION}+ag.{revision}");
        let mut versions = Versions {
            connection: Some(RemoteConnectionStatus {
                address: "unix:///tmp/server.sock".into(),
                version: Some(version(10)),
                is_local_daemon: true,
                is_managed_daemon: true,
            }),
            server: Some(version(9)),
            successor: Some(version(10)),
            cli: Some(version(8)),
            last_upgrade: Some(
                "Updated from 0.178.0+ag.8 to 0.178.0+ag.9 · 2 chats transferred".into(),
            ),
        };
        let mut status = ForkStatus {
            latest: Some(format!("v{}", version(9))),
            notice: crate::history_cell::ForkNotice::Current,
            ..Default::default()
        };
        let stale = tab(90, &status, &versions, &version(9));
        let values: Vec<_> = stale
            .fields
            .iter()
            .map(|(_, field)| field.value.clone())
            .collect();
        assert_eq!(
            &values[..5],
            &[
                UPSTREAM_VERSION.to_owned(),
                version(10),
                version(9),
                format!("{} (current)\n{} (taking over)", version(9), version(10)),
                version(8)
            ]
        );
        assert_ne!(stale.fields[1].1.id, stale.fields[3].1.id);
        assert_ne!(stale.fields[2].1.id, stale.fields[4].1.id);
        assert!(
            values
                .iter()
                .any(|s| s == "Release information is out of date")
        );
        assert!(!stale.fields.iter().any(|(_, f)| f.url.is_some()));
        versions.server = versions.successor.take();
        status.latest = Some(format!("v{}", version(10)));
        status.fork_published = Some("Dec 15, 2026 at 8:03 PM PST".into());
        status.notice = crate::history_cell::ForkNotice::Available(status.latest.clone().unwrap());
        let refreshed = tab(42, &status, &versions, &version(9));
        assert_eq!(refreshed.fields[3].1.value, version(10));
        assert!(
            refreshed
                .fields
                .iter()
                .any(|(_, field)| field.label == "Last server update"
                    && field.value.contains("2 chats transferred"))
        );
        assert!(
            refreshed
                .fields
                .iter()
                .any(|(_, f)| f.label == "Fork published" && f.value.contains("8:03 PM"))
        );
    }

    #[test]
    fn ag_updates_compares_upstream_versions_and_links_release_and_integration_fields() {
        let server = RemoteConnectionStatus {
            address: "unix:///tmp/server.sock".into(),
            version: Some(format!("v{UPSTREAM_VERSION}+ag.7")),
            is_local_daemon: true,
            is_managed_daemon: true,
        };
        let pr = "https://github.com/agoodkind/codex/pull/12";
        let run = "https://github.com/agoodkind/codex/actions/runs/10";
        let status = ForkStatus {
            notice: crate::history_cell::ForkNotice::Building("0.178.0".into()),
            upstream: Some("0.178.0".into()),
            latest: Some(format!("v{UPSTREAM_VERSION}+ag.8")),
            fork_published: None,
            published: Some("Dec 12, 2026 at 10:04 AM PST".into()),
            checked: Some("Dec 12, 2026 at 10:06 AM PST".into()),
            link: Some(("PR #12".into(), pr.into())),
            workflow: Some(run.into()),
        };
        let mut versions = Versions {
            connection: Some(server),
            ..Default::default()
        };
        let updates = tab(80, &status, &versions, UPSTREAM_VERSION);
        assert_eq!(
            updates.fields[1].1.value,
            format!("{UPSTREAM_VERSION}+ag.7")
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
                &format!(
                    "https://github.com/agoodkind/codex/releases/tag/v{UPSTREAM_VERSION}+ag.8"
                ),
                pr,
                run,
            ]
        );
        versions.connection.as_mut().unwrap().version = Some("v0.1.0".into());
        assert!(
            tab(40, &status, &versions, UPSTREAM_VERSION).fields[1]
                .1
                .value
                .contains("differs")
        );
    }
}
