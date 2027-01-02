use super::Action;
use super::Hit;
use crossterm::event::KeyCode;

#[derive(Debug, PartialEq, Eq)]
pub enum DraftNavigation {
    Focus(usize, Action),
    Leave,
    Collapse(usize),
    Activate(usize, Action),
    Clear,
}

pub fn draft_navigation(
    tiles: &[Hit],
    focused: Option<(usize, Action)>,
    key: KeyCode,
    can_focus: bool,
) -> DraftNavigation {
    use Action::Fullscreen;
    use Action::Remove;
    use Action::Widen;
    use DraftNavigation::Activate;
    use DraftNavigation::Clear;
    use DraftNavigation::Collapse;
    use DraftNavigation::Focus;
    use DraftNavigation::Leave;

    let Some((index, corner)) = focused.filter(|(index, _)| *index < tiles.len()) else {
        if key == KeyCode::Up && can_focus && !tiles.is_empty() {
            return Focus(0, Remove);
        }
        return Clear;
    };

    match key {
        KeyCode::Up => Focus(index, Remove),
        KeyCode::Down if corner == Remove => Focus(index, Fullscreen),
        KeyCode::Down => Leave,
        KeyCode::Right if corner == Widen => Focus(index, Fullscreen),
        KeyCode::Right if index + 1 < tiles.len() => Focus(index + 1, Remove),
        KeyCode::Left if corner == Fullscreen => Focus(index, Widen),
        KeyCode::Left if index > 0 && corner == Widen => Focus(index - 1, Fullscreen),
        KeyCode::Left if index > 0 => Focus(index - 1, Remove),
        KeyCode::Left | KeyCode::Right => Focus(index, corner),
        KeyCode::Enter => Activate(index, corner),
        KeyCode::Esc => Collapse(index),
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('r') => Activate(index, Remove),
        _ => Clear,
    }
}
