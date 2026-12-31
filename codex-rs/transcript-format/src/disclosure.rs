//! [ag] Choose transcript headings and keyboard focus without drawing terminal cells.

#[cfg(test)]
mod tests;

pub fn collapsed_control(last_call: Option<&str>) -> &'static str {
    if last_call.is_some_and(|label| label.starts_with("Search")) {
        "⌕"
    } else {
        "▸"
    }
}

pub fn clickable(group: bool, tool: bool, over_link: impl FnOnce() -> bool) -> bool {
    (group || tool) && !over_link()
}

#[derive(Debug, PartialEq, Eq)]
pub enum Focus<T> {
    Group,
    Tool(usize, T),
    Outside,
}

/// Up returns to the group header before leaving the group.
pub fn navigate<T>(
    mut tools: impl DoubleEndedIterator<Item = (usize, T)>,
    header: usize,
    selected: Option<usize>,
    up: bool,
) -> Focus<T> {
    if up {
        let Some(current) = selected else {
            return Focus::Outside;
        };
        return match tools.rfind(|(row, _)| *row < current) {
            Some((row, id)) => Focus::Tool(row, id),
            None => Focus::Group,
        };
    }
    let current = selected.unwrap_or(header);
    match tools.find(|(row, _)| *row > current) {
        Some((row, id)) => Focus::Tool(row, id),
        None => Focus::Outside,
    }
}
