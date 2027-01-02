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
            // A parked chat can return with completed turns before their items load.
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            if let Some(thread) = self.thread_id() {
                crate::fork_update::check_resumed_history(thread, turns);
            }
            return;
        };
        let previous = &turns[turns.len() - 2];
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(thread) = self.thread_id()
            && let Some(notice) = history_cell::InterruptionNotice::update(previous)
        {
            crate::fork_update::remember_resumed_update(thread, active, notice);
        }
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

    pub(crate) fn resumed_source(&self) -> Option<String> {
        let recovery = self.turn_lifecycle.fork.recovery.as_ref()?;
        self.running_recovery().then(|| recovery.source.clone())
    }

    pub(crate) fn update_frame(&self, focused: bool) {
        let painted = self.turn_lifecycle.fork.update_painted.replace(false);
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if focused
            && painted
            && let Some(thread) = self.thread_id()
        {
            crate::fork_update::viewed_update(thread, &self.frame_requester);
        }
    }

    fn recovery_notice(&self) -> Option<Line<'static>> {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(thread) = self.thread_id()
            && let Some(line) = crate::fork_update::resumed_update(thread, &self.frame_requester)
        {
            return Some(line);
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if let Some(line) = crate::fork_update::completion(&self.frame_requester) {
            return Some(line);
        }
        let recovery = self.turn_lifecycle.fork.recovery.as_ref()?;
        if !self.running_recovery() {
            return None;
        }
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        if self
            .thread_id()
            .is_some_and(|thread| crate::fork_update::combined_source(thread, &recovery.source))
        {
            return None;
        }
        recovery.notice.daemon_line()
    }
}

#[derive(Clone, Copy)]
pub(crate) enum StatusUpdate<'a> {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    Countdown(u64),
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
    DaemonCountdown(u64),
    Recovery(&'a ChatWidget),
}

impl<'a> StatusUpdate<'a> {
    pub(super) fn for_chat(chat: &'a ChatWidget) -> Option<Self> {
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
        match crate::fork_update::restart_notice() {
            Some(crate::cli_restart::RestartNotice::Countdown(seconds)) => {
                return Some(Self::Countdown(seconds));
            }
            Some(crate::cli_restart::RestartNotice::DaemonCountdown(seconds)) => {
                return Some(Self::DaemonCountdown(seconds));
            }
            _ => {}
        }
        chat.recovery_notice().map(|_| Self::Recovery(chat))
    }

    fn line(self) -> Option<Line<'static>> {
        match self {
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            Self::Countdown(seconds) => Some(super::rendering::update_notice::countdown(seconds)),
            #[cfg(any(target_os = "macos", target_os = "linux", target_os = "windows"))]
            Self::DaemonCountdown(seconds) => {
                Some(super::rendering::update_notice::daemon_countdown(seconds))
            }
            Self::Recovery(chat) => {
                let mut line = chat.recovery_notice()?;
                if let Some(last) = line.spans.last_mut()
                    && let Some(text) = last.content.strip_suffix('.')
                {
                    last.content = text.to_owned().into();
                }
                Some(line)
            }
        }
    }

    pub(crate) fn append(self, lines: &mut Vec<Line<'static>>, width: u16) {
        let Some(line) = self.line() else { return };
        let header = &mut lines[0];
        if header.width() + 3 + line.width() <= usize::from(width) {
            header.push_span(" · ".dim());
            for span in line.spans {
                header.push_span(span.patch_style(line.style));
            }
        } else {
            lines.extend(crate::wrapping::word_wrap_lines(
                &[line],
                usize::from(width),
            ));
        }
    }

    pub(crate) fn note_visible(self, area: ratatui::layout::Rect, lines: &[Line<'_>]) {
        if let Self::Recovery(chat) = self
            && !area.is_empty()
            && usize::from(area.height) >= lines.len()
        {
            chat.turn_lifecycle.fork.update_painted.set(true);
        }
    }
}

impl Renderable for StatusUpdate<'_> {
    fn render(&self, area: ratatui::layout::Rect, buffer: &mut ratatui::buffer::Buffer) {
        if let Some(line) = self.line() {
            let lines = crate::wrapping::word_wrap_lines(&[line], usize::from(area.width));
            self.note_visible(area, &lines);
            Renderable::render(&Paragraph::new(lines), area, buffer);
        }
    }

    fn desired_height(&self, width: u16) -> u16 {
        self.line().map_or(0, |line| {
            Paragraph::new(line)
                .wrap(Wrap { trim: true })
                .desired_height(width)
        })
    }
}
