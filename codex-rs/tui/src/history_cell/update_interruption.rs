//! [ag] Count the time the update interrupted the conversation or terminal input.

use super::InterruptionNotice;
use codex_app_server_protocol::Turn;
use codex_app_server_protocol::update_interruption::UPGRADE_INTERRUPTION;
use codex_app_server_protocol::update_interruption::parse_details;
use codex_app_server_protocol::update_interruption::upgrade_interruption_ms;
use ratatui::style::Color;
use ratatui::text::Line;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum InterruptionKind {
    Manual,
    Update {
        version: Option<String>,
        start_ms: Option<u64>,
        elapsed_ms: Option<u64>,
    },
}

impl InterruptionNotice {
    pub(crate) fn updated() -> Self {
        Self(
            None,
            InterruptionKind::Update {
                version: Some(codex_build_info::runtime_version().to_owned()),
                start_ms: None,
                elapsed_ms: None,
            },
        )
    }

    pub(crate) fn manual(turn_id: Option<String>) -> Self {
        Self(turn_id, InterruptionKind::Manual)
    }

    pub(crate) fn is_update(turn: &Turn) -> bool {
        turn.error.as_ref().is_some_and(|error| {
            error.message == UPGRADE_INTERRUPTION
                || upgrade_interruption_ms(&error.message).is_some()
        })
    }

    pub(crate) fn update(turn: &Turn) -> Option<Self> {
        let error = turn.error.as_ref()?;
        if !Self::is_update(turn) {
            return None;
        }
        let details = error
            .additional_details
            .as_deref()
            .and_then(parse_details)
            .filter(|(version, _)| codex_build_info::release_version(version).is_some());
        Some(Self(
            Some(turn.id.clone()),
            InterruptionKind::Update {
                version: details.map(|(version, _)| version.to_owned()),
                start_ms: details.and_then(|(_, start)| start),
                elapsed_ms: upgrade_interruption_ms(&error.message),
            },
        ))
    }

    pub(crate) fn include_restart(mut self, started: Option<u64>, end: u64) -> Self {
        if let InterruptionKind::Update {
            version,
            start_ms,
            elapsed_ms,
        } = &mut self.1
        {
            *version = Some(codex_build_info::runtime_version().to_owned());
            if let Some(start) = started.filter(|start| *start <= end) {
                let cli = end - start;
                *elapsed_ms = match (*start_ms, *elapsed_ms) {
                    (Some(server), Some(duration)) => {
                        let server_end = server.saturating_add(duration);
                        let overlap = end.min(server_end).saturating_sub(start.max(server));
                        Some(duration.saturating_add(cli - overlap))
                    }
                    // Older servers did not record when the pause began.
                    (None, Some(duration)) => Some(duration),
                    (_, None) => Some(cli),
                };
            }
        }
        self
    }
}

pub(super) fn line(version: Option<&str>, elapsed_ms: Option<u64>) -> Line<'static> {
    let mut text = "✓ Codex updated".to_owned();
    if let Some(version) = version {
        text.push_str(&format!(" to version {version}"));
    }
    if let Some(elapsed_ms) = elapsed_ms {
        let minutes = elapsed_ms / 60_000;
        let seconds = elapsed_ms / 1_000 % 60;
        let mut parts = Vec::new();
        for (count, unit) in [(minutes, "minute"), (seconds, "second")] {
            if count == 1 {
                parts.push(format!("1 {unit}"));
            } else if count > 1 {
                parts.push(format!("{count} {unit}s"));
            }
        }
        let duration = if parts.is_empty() {
            "less than a second".to_owned()
        } else {
            parts.join(" ")
        };
        text.push_str(&format!(" (took {duration})"));
    }
    text.push('.');
    Line::from(text).style(Color::Green)
}
