//! [ag] Live and replayed notices use the duration that the daemon measured.

use super::InterruptionNotice;
use codex_app_server_protocol::Turn;
use codex_app_server_transport::daemon_recovery::UPGRADE_INTERRUPTION;
use codex_app_server_transport::daemon_recovery::upgrade_interruption_ms;
use ratatui::text::Line;

impl InterruptionNotice {
    pub(crate) fn manual(turn_id: Option<String>) -> Self {
        Self(turn_id, None)
    }

    pub(crate) fn is_update(turn: &Turn) -> bool {
        turn.error.as_ref().is_some_and(|error| {
            error.message == UPGRADE_INTERRUPTION
                || upgrade_interruption_ms(&error.message).is_some()
        })
    }

    pub(crate) fn timed_update(turn: &Turn) -> Option<Self> {
        let elapsed_ms = upgrade_interruption_ms(&turn.error.as_ref()?.message)?;
        Some(Self(Some(turn.id.clone()), Some(elapsed_ms)))
    }
}

pub(super) fn line(elapsed_ms: u64) -> Line<'static> {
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
    Line::from(format!(
        "■ Conversation interrupted for {duration} while Codex installed an update."
    ))
    .style(crate::style::secondary_text_style())
}
