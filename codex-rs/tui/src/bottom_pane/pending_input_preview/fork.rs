//! [ag] Show the keys that take back or send every waiting message.

use super::*;

/// Shortcuts for the hint line. The configured keymap supplies both.
#[derive(Default)]
pub(in crate::bottom_pane) struct QueueHints {
    pub(in crate::bottom_pane) take_back: Option<key_hint::ShortcutHint>,
    pub(in crate::bottom_pane) send_now: Option<key_hint::ShortcutHint>,
    /// The composer ignores both shortcuts while its server is unavailable.
    pub(in crate::bottom_pane) restricted: bool,
    pub(in crate::bottom_pane) can_take_back: bool,
    pub(in crate::bottom_pane) can_send_now: bool,
}

impl QueueHints {
    pub(super) fn line(&self) -> Option<HyperlinkLine> {
        if self.restricted {
            return None;
        }
        let mut spans = Vec::new();
        for (key, action) in [
            (self.take_back.filter(|_| self.can_take_back), " take back"),
            (self.send_now.filter(|_| self.can_send_now), " send now"),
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
