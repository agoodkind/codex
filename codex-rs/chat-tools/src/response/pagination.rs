use codex_app_server_protocol::Turn;

pub fn page(
    history: &[Turn],
    cursor: Option<&str>,
    turn_limit: u32,
) -> Result<(Vec<Turn>, Option<String>), String> {
    let end = match cursor {
        Some(cursor) => history
            .iter()
            .position(|turn| turn.id == cursor)
            .ok_or_else(|| format!("Unknown cursor: {cursor}"))?,
        None => history.len(),
    };
    let turns: Vec<_> = history[..end]
        .iter()
        .rev()
        .take(turn_limit as usize)
        .cloned()
        .collect();
    let next_cursor = if end > turns.len() {
        turns.last().map(|turn| turn.id.clone())
    } else {
        None
    };
    Ok((turns, next_cursor))
}
