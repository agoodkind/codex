//! [ag] Show the keys that take back or send every waiting message.

use super::*;
use codex_pane_policy::QueueActions;
use codex_pane_policy::Shortcuts;

/// Plain shortcuts apply only while the composer is empty.
#[derive(Default)]
pub(in crate::bottom_pane) struct QueueHints {
    pub(in crate::bottom_pane) empty_composer: std::cell::Cell<bool>,
    pub(in crate::bottom_pane) actions: QueueActions,
    pub(in crate::bottom_pane) interrupt_steers: bool,
    pub(in crate::bottom_pane) take_back: Option<key_hint::ShortcutHint>,
    pub(in crate::bottom_pane) send_now: Option<key_hint::ShortcutHint>,
    /// The composer ignores both shortcuts while its server is unavailable.
    pub(in crate::bottom_pane) restricted: bool,
}

impl QueueHints {
    fn shortcuts(&self) -> Shortcuts {
        self.actions
            .shortcuts(self.empty_composer.get(), self.restricted)
    }

    pub(super) fn interrupt_key(
        &self,
        configured: Option<key_hint::ShortcutHint>,
    ) -> Option<key_hint::ShortcutHint> {
        if self.interrupt_steers && self.empty_composer.get() && !self.restricted {
            return Some(key_hint::plain(KeyCode::Enter).into());
        }
        if self.shortcuts().send_now {
            self.send_now
        } else {
            configured
        }
    }

    pub(super) fn line(&self) -> Option<HyperlinkLine> {
        let shortcuts = self.shortcuts();
        let mut spans = Vec::new();
        for (key, action) in [
            (
                shortcuts
                    .edit_last
                    .then(|| key_hint::plain(KeyCode::Esc).into()),
                " edit last",
            ),
            (self.take_back.filter(|_| shortcuts.take_back), " take back"),
            (
                shortcuts
                    .steer
                    .then(|| key_hint::plain(KeyCode::Enter).into()),
                " steer",
            ),
            (self.send_now.filter(|_| shortcuts.send_now), " send now"),
        ] {
            let Some(key) = key else {
                continue;
            };
            if !spans.is_empty() {
                spans.push(" · ".dim());
            }
            spans.extend(key.spans());
            spans.push(action.dim());
        }
        if spans.is_empty() {
            return None;
        }
        spans.insert(0, "    ".into());
        Some(HyperlinkLine::new(Line::from(spans)))
    }
}
