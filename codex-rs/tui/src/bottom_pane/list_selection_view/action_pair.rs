//! [ag] Render the primary action and navigation button as one row in the picker.
use super::*;
use crate::bottom_pane::picker_style::ForkPickerStyles;
use crossterm::event::MouseEvent;

const GAP: usize = 2;

impl SelectionItem {
    pub(super) fn has_action_pair(&self) -> bool {
        self.delegation_group
            .as_ref()
            .is_some_and(|group| group.secondary_action.is_some())
    }

    fn secondary_label(&self) -> &'static str {
        self.delegation_group
            .as_ref()
            .and_then(|group| group.secondary_action)
            .expect("paired picker action")
    }

    fn action_widths(&self) -> (usize, usize) {
        (self.name.width() + 4, self.secondary_label().width() + 4)
    }
}

impl ListSelectionView {
    pub(super) fn focus_primary(&self) {
        if let Some(picker) = &self.fork_picker {
            picker.secondary_focused.set(false);
        }
    }

    pub(super) fn secondary_focused(&self) -> bool {
        self.fork_picker
            .as_ref()
            .is_some_and(|picker| picker.secondary_focused.get())
    }

    pub(super) fn navigate_action_pair(&self, key: KeyEvent) -> bool {
        let Some(picker) = &self.fork_picker else {
            return false;
        };
        if !self
            .selected_actual_idx()
            .and_then(|index| self.active_items().get(index))
            .is_some_and(SelectionItem::has_action_pair)
        {
            return false;
        }
        if self.keymap.move_left.is_pressed(key) {
            picker.secondary_focused.set(false);
        } else if self.keymap.move_right.is_pressed(key) {
            picker.secondary_focused.set(true);
        } else if key.modifiers.is_empty() && key.code == KeyCode::Tab {
            picker
                .secondary_focused
                .set(!picker.secondary_focused.get());
        } else {
            return false;
        }
        true
    }

    pub(super) fn paint_action_pair(
        &self,
        row: &mut GenericDisplayRow,
        item: &SelectionItem,
        focused: bool,
        width: usize,
    ) {
        let styles = ForkPickerStyles::new(self.fork_background(), None);
        let focus = selection_style().bold();
        let secondary = self.secondary_focused();
        let first = Span::styled(
            format!("[ {} ]", item.name),
            if focused && !secondary {
                focus
            } else {
                styles.value
            },
        );
        let second = Span::styled(
            format!("[ {} ]", item.secondary_label()),
            if focused && secondary {
                focus
            } else {
                styles.secondary
            },
        );
        let (left, right) = item.action_widths();
        let mut lines = vec![Line::from(vec!["  ".into(), first])];
        if width >= 2 + left + GAP + right {
            lines[0].push_span(" ".repeat(GAP));
            lines[0].push_span(second);
        } else {
            lines.push(Line::from(vec!["  ".into(), second]));
        }
        row.action_pair = true;
        row.wrapped_name = lines
            .into_iter()
            .map(crate::terminal_hyperlinks::HyperlinkLine::from)
            .collect();
    }

    pub(super) fn click_action_pair(
        &mut self,
        index: usize,
        area: Rect,
        mouse: MouseEvent,
    ) -> bool {
        let item = &self.active_items()[index];
        if !item.has_action_pair() {
            return false;
        }
        let (left, right) = item.action_widths();
        let x = usize::from(mouse.column - area.x);
        let y = mouse.row - area.y;
        let (back_x, back_y) = if usize::from(area.width) >= 2 + left + GAP + right {
            (2 + left + GAP, 0)
        } else {
            (2, 1)
        };
        if y == back_y && (back_x..back_x + right).contains(&x) {
            self.on_ctrl_c();
            return true;
        }
        self.focus_primary();
        y != 0 || !(2..2 + left).contains(&x)
    }
}
