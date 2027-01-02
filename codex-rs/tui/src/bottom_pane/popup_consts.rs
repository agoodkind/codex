//! Shared popup-related constants for bottom pane widgets.

use ratatui::style::Stylize;
use ratatui::text::Line;

use crate::key_hint;
use crate::key_hint::ShortcutHint;
use crate::keymap::ListAction;
use crate::keymap::ListKeymap;
use crossterm::event::KeyCode;
use crossterm::event::KeyEvent;

/// Maximum number of rows any popup should attempt to display.
/// Keep this consistent across all popups for a uniform feel.
pub(crate) const MAX_POPUP_ROWS: usize = 8;

/// Standard footer hint text used by popups.
pub(crate) fn standard_popup_hint_line() -> Line<'static> {
    Line::from(vec![
        "Press ".into(),
        key_hint::plain(KeyCode::Enter).into(),
        " to confirm or ".into(),
        key_hint::plain(KeyCode::Esc).into(),
        " to go back".into(),
    ])
}

/// Compact footer for shared pickers, using only the configured list actions.
pub(crate) fn picker_hint_line_for_keymap(list_keymap: &ListKeymap) -> Line<'static> {
    let mut spans = Vec::new();
    for (action, label) in [(ListAction::Accept, "select"), (ListAction::Cancel, "back")] {
        if let Some(hint) = list_keymap.primary_hint(action) {
            if !spans.is_empty() {
                spans.push(" · ".dim());
            }
            spans.extend(hint.spans());
            spans.push(format!(" {label}").dim());
        }
    }
    spans.into()
}

// [ag] Checkbox pickers support Space as well as the configured accept action.
pub(crate) fn checkbox_picker_hint_line(list_keymap: &ListKeymap) -> Line<'static> {
    let mut toggle_keys = list_keymap
        .primary_hint(ListAction::Accept)
        .into_iter()
        .map(ShortcutHint::display_label)
        .collect::<Vec<_>>();
    let space_event = KeyEvent::from(KeyCode::Char(' '));
    if matches!(
        list_keymap.action_for(space_event),
        None | Some(ListAction::Accept)
    ) && !list_keymap.has_chord_prefix(space_event)
    {
        let space_label = key_hint::plain(space_event.code).display_label();
        if !toggle_keys.contains(&space_label) {
            toggle_keys.push(space_label);
        }
    }
    let mut hints = Vec::new();
    if !toggle_keys.is_empty() {
        hints.push((toggle_keys.join("/"), "toggle".into()));
    }
    if let Some(cancel) = list_keymap.primary_hint(ListAction::Cancel) {
        hints.push((cancel.display_label(), "back".into()));
    }
    super::footer_hint_items_line(&hints)
}

// [ag] Preserve the configured selection and back shortcuts.
pub(super) fn plan_hint_line(keymap: &ListKeymap) -> Line<'static> {
    let mut hints = picker_hint_line_for_keymap(keymap);
    let space = KeyEvent::from(KeyCode::Char(' '));
    if keymap.action_for(space).is_none() && !keymap.has_chord_prefix(space) {
        hints.push_span(" · ".dim());
        hints.push_span(key_hint::plain(space.code));
        hints.push_span(" toggle".dim());
    }
    if let Some(end) = keymap.primary_hint(ListAction::JumpBottom) {
        hints.push_span(" · ".dim());
        hints.spans.extend(end.spans());
        hints.push_span(" last row".dim());
    }
    hints
}

pub(crate) fn accept_cancel_hint_line(
    accept: Option<ShortcutHint>,
    accept_label: &'static str,
    cancel: Option<ShortcutHint>,
    cancel_label: &'static str,
) -> Line<'static> {
    let mut spans = Vec::new();
    if let Some(accept) = accept {
        spans.push("Press ".dim());
        spans.extend(accept.spans());
        spans.push(format!(" {accept_label}").dim());
    }
    if let Some(cancel) = cancel {
        spans.push(if spans.is_empty() { "Press " } else { " or " }.dim());
        spans.extend(cancel.spans());
        spans.push(format!(" {cancel_label}").dim());
    }
    spans.into()
}
