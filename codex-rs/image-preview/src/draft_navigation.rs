use super::Action;
use super::Hit;
use crossterm::event::KeyCode;

#[derive(Debug, PartialEq, Eq)]
pub enum DraftNavigation {
    Focus(Option<usize>),
    Collapse(usize),
    Activate(usize, Action),
    Clear,
}

pub fn draft_navigation(
    tiles: &[Hit],
    focused: Option<usize>,
    key: KeyCode,
    can_focus: bool,
    expanded: impl FnOnce(&Hit) -> bool,
) -> DraftNavigation {
    let Some(index) = focused.filter(|index| *index < tiles.len()) else {
        if key == KeyCode::Up
            && can_focus
            && let Some(last) = tiles.len().checked_sub(1)
        {
            return DraftNavigation::Focus(Some(last));
        }
        return DraftNavigation::Clear;
    };
    let hit = &tiles[index];
    let action = match key {
        KeyCode::Left => return DraftNavigation::Focus(Some(index.saturating_sub(1))),
        KeyCode::Right => return DraftNavigation::Focus(Some((index + 1).min(tiles.len() - 1))),
        KeyCode::Up | KeyCode::Down => {
            let up = key == KeyCode::Up;
            let focus = nearest_on_row(tiles, index, up).or(up.then_some(index));
            return DraftNavigation::Focus(focus);
        }
        KeyCode::Esc => return DraftNavigation::Collapse(index),
        KeyCode::Enter if expanded(hit) => Action::External,
        KeyCode::Enter | KeyCode::Char('e') => Action::Toggle,
        KeyCode::Char('f') => Action::Fullscreen,
        KeyCode::Char('o') => Action::External,
        KeyCode::Backspace | KeyCode::Delete | KeyCode::Char('r') => Action::Remove,
        _ => return DraftNavigation::Clear,
    };
    DraftNavigation::Activate(index, action)
}

fn nearest_on_row(tiles: &[Hit], index: usize, up: bool) -> Option<usize> {
    let hit = &tiles[index];
    let row = if up {
        tiles[..index]
            .iter()
            .rev()
            .find(|tile| tile.area.y < hit.area.y)
    } else {
        tiles[index + 1..]
            .iter()
            .find(|tile| tile.area.y > hit.area.y)
    }?
    .area
    .y;
    tiles
        .iter()
        .enumerate()
        .filter(|(_, tile)| tile.area.y == row)
        .min_by_key(|(_, tile)| tile.area.x.abs_diff(hit.area.x))
        .map(|(index, _)| index)
}
