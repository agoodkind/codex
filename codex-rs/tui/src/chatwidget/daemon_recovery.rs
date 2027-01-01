//! [ag] A daemon interruption belongs to its continuation, even after the CLI restarts.

use super::*;
use codex_update_receipts::TurnState;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;

#[derive(Debug)]
pub(super) struct Recovery {
    source: String,
    active: String,
    notice: history_cell::InterruptionNotice,
}

fn receipt(turn: &Turn, state: TurnState) -> codex_update_receipts::Turn {
    codex_update_receipts::Turn {
        id: turn.id.clone(),
        root_turn_id: turn.root_turn_id.clone(),
        client_turn_id: turn.client_turn_id.clone(),
        state,
    }
}

impl ChatWidget {
    pub(crate) fn daemon_continuation(turns: &[Turn]) -> Option<&str> {
        let [.., previous, active] = turns else {
            return None;
        };
        if active.status != TurnStatus::InProgress
            || previous.status != TurnStatus::Interrupted
            || !history_cell::InterruptionNotice::is_update(previous)
        {
            return None;
        }
        codex_update_receipts::active_continuation(&[
            receipt(active, TurnState::Running),
            receipt(previous, TurnState::InterruptedByUpdate),
        ])?;
        Some(&active.id)
    }

    pub(super) fn remember_daemon_recovery(&mut self, turns: &[Turn]) {
        let Some(active) = Self::daemon_continuation(turns) else {
            return;
        };
        let previous = &turns[turns.len() - 2];
        if let Some(notice) = history_cell::InterruptionNotice::update(previous) {
            self.turn_lifecycle.fork.recovery = Some(Recovery {
                source: previous.id.clone(),
                active: active.to_owned(),
                notice,
            });
        }
    }

    pub(super) fn recovery_source(&self, id: &str) -> bool {
        self.turn_lifecycle
            .fork
            .recovery
            .as_ref()
            .is_some_and(|r| r.source == id)
    }

    pub(super) fn running_recovery(&self) -> bool {
        self.is_agent_turn_running()
            && self
                .turn_lifecycle
                .fork
                .recovery
                .as_ref()
                .is_some_and(|recovery| self.last_turn_id() == Some(recovery.active.as_str()))
    }

    pub(super) fn recovery_notice(&self) -> Option<Paragraph<'static>> {
        let recovery = self.turn_lifecycle.fork.recovery.as_ref()?;
        if !self.running_recovery() {
            return None;
        }
        let mut line = recovery.notice.daemon_line()?;
        line.push_span(" Work resumed automatically.");
        Some(Paragraph::new(line).wrap(Wrap { trim: true }))
    }
}
