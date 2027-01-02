use super::*;
use crossterm::event::MouseButton;
use crossterm::event::MouseEvent;
use crossterm::event::MouseEventKind;

pub(super) struct ForkPicker {
    pub(super) fork_style: bool,
    pub(super) secondary_focused: Cell<bool>,
    pub(super) row_hit_areas: RefCell<Vec<(Rect, usize)>>,
}

impl ListSelectionView {
    pub(super) fn painted_rows_area(&self) -> Option<Rect> {
        self.fork_picker
            .as_ref()?
            .row_hit_areas
            .borrow()
            .iter()
            .map(|(area, _)| *area)
            .reduce(|area, row| area.union(row))
    }

    pub(super) fn handle_picker_mouse(&mut self, mouse: MouseEvent) {
        let Some(picker) = &self.fork_picker else {
            return;
        };
        let index = picker
            .row_hit_areas
            .borrow()
            .iter()
            .find(|(area, _)| area.contains((mouse.column, mouse.row).into()))
            .copied();
        let Some((area, index)) = index else {
            return;
        };
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if mouse.modifiers.is_empty() => {
                let Some(&actual_index) = self.filtered_indices.get(index) else {
                    return;
                };
                if self.enabled_actual_idx(actual_index).is_none() {
                    return;
                }
                if self.click_action_pair(actual_index, area, mouse) {
                    return;
                }
                if self.state.selected_idx.replace(index) != Some(index) {
                    let len = self.visible_len();
                    let visible = self.visible_rows(len);
                    self.state.ensure_visible(len, visible);
                    self.fire_selection_changed();
                }
                self.accept(
                    SelectionActionKind::Primary,
                    crate::key_hint::plain(KeyCode::Enter),
                );
            }
            MouseEventKind::ScrollUp => self.move_up(),
            MouseEventKind::ScrollDown => self.move_down(),
            _ => {}
        }
    }
}
