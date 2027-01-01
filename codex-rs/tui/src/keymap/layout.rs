//! [ag] Resolve keyboard layouts and copy precedence before dispatch.

use super::*;

impl RuntimeKeymap {
    /// Resolve the layout before a fixed shortcut can intercept a configured
    /// binding on the focused surface. Key capture needs the original character.
    pub(crate) fn resolve_layout(
        &self,
        event: KeyEvent,
        matcher: &KeyChordMatcher,
        contexts: impl FnOnce() -> KeymapContextSet,
    ) -> KeyEvent {
        self.resolve_layout_with_copy(event, matcher, contexts).0
    }

    pub(crate) fn resolve_layout_with_copy(
        &self,
        event: KeyEvent,
        matcher: &KeyChordMatcher,
        contexts: impl FnOnce() -> KeymapContextSet,
    ) -> (KeyEvent, crate::text_selection::BaseCommandCopy) {
        use crate::text_selection::BaseCommandCopy;

        let (fallback, bound_copy) = if let Some(fallback) = key_hint::base_layout_shortcut(event) {
            (fallback, BaseCommandCopy::Allowed)
        } else if crate::text_selection::has_base_command_c(event) {
            (event, BaseCommandCopy::Suppressed)
        } else {
            return (event, BaseCommandCopy::Allowed);
        };
        let contexts = contexts();
        if contexts.captures_raw_keys() {
            return (event, bound_copy);
        }
        // List and approval surfaces reserve Ctrl+C for cancellation even when
        // the active layout character is configured as an approval shortcut.
        if (contexts.contains(KeymapContext::Approval) || contexts.contains(KeymapContext::List))
            && fallback.code == KeyCode::Char('c')
        {
            return (fallback, BaseCommandCopy::Allowed);
        }
        // Match against the press identity without changing the dispatched kind.
        let press = KeyEvent {
            kind: crossterm::event::KeyEventKind::Press,
            ..event
        };
        if self.has_single_binding(press, contexts) {
            return (event, bound_copy);
        }
        match matcher.clone().advance(press, &self.chords, contexts) {
            KeyChordMatch::Pending(_) | KeyChordMatch::Completed(_) | KeyChordMatch::Cancelled => {
                (event, bound_copy)
            }
            KeyChordMatch::Ignored | KeyChordMatch::PassThrough => {
                (fallback, BaseCommandCopy::Allowed)
            }
        }
    }
}
