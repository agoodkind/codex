//! [ag] Live and replayed notices use the duration that the daemon measured.

use super::InterruptionNotice;
use codex_app_server_protocol::Turn;
use codex_app_server_transport::daemon_recovery::UPGRADE_INTERRUPTION;
use codex_app_server_transport::daemon_recovery::upgrade_interruption_ms;
use ratatui::style::Style;
use ratatui::text::Line;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InterruptionKind {
    Manual,
    Update(Option<u64>),
}

impl InterruptionNotice {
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
        let message = &turn.error.as_ref()?.message;
        if let Some(elapsed_ms) = upgrade_interruption_ms(message) {
            Some(Self(
                Some(turn.id.clone()),
                InterruptionKind::Update(Some(elapsed_ms)),
            ))
        } else if message == UPGRADE_INTERRUPTION {
            Some(Self(Some(turn.id.clone()), InterruptionKind::Update(None)))
        } else {
            None
        }
    }
}

pub(super) fn line(elapsed_ms: Option<u64>) -> Line<'static> {
    let text = match elapsed_ms {
        Some(elapsed_ms) => {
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
            format!("⟳ Conversation interrupted for {duration} while Codex installed an update.")
        }
        None => "⟳ Conversation interrupted while Codex installed an update.".to_owned(),
    };
    Line::from(text).style(Style::default().fg(crate::style::accent_color()))
}
