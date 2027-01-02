use codex_app_server_protocol::ThreadItemsListAnchor;
use codex_app_server_protocol::ThreadItemsListCursor;
use codex_app_server_protocol::Turn;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemCursor {
    turn_id: String,
    cursor: String,
}

#[derive(Default)]
pub struct ItemPages(HashMap<String, String>);

impl ItemPages {
    pub fn request(cursor: Option<&ItemCursor>, turn_id: &str) -> Option<ThreadItemsListCursor> {
        Self::position(cursor, turn_id).map(|item| {
            ThreadItemsListCursor::Anchor(ThreadItemsListAnchor::Item {
                item_id: item.to_owned(),
            })
        })
    }

    fn position<'a>(cursor: Option<&'a ItemCursor>, turn_id: &str) -> Option<&'a str> {
        cursor
            .filter(|c| c.turn_id == turn_id)
            .map(|c| c.cursor.as_str())
    }

    pub fn record(&mut self, turn: &Turn, next: Option<String>) {
        if next.is_some()
            && let Some(first) = turn.items.first()
        {
            self.0.insert(turn.id.clone(), first.id().to_string());
        }
    }

    pub fn legacy(
        &mut self,
        turns: &mut [Turn],
        cursor: Option<&ItemCursor>,
    ) -> Result<(), String> {
        for turn in turns {
            if let Some(before) = Self::position(cursor, &turn.id) {
                let end = turn
                    .items
                    .iter()
                    .position(|item| item.id() == before)
                    .ok_or("The item cursor expired. Read the latest turn again.")?;
                turn.items.truncate(end);
            }
            if turn.items.len() > super::READ_ITEMS_PER_TURN as usize {
                let start = turn.items.len() - super::READ_ITEMS_PER_TURN as usize;
                self.0
                    .insert(turn.id.clone(), turn.items[start].id().to_string());
            }
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        mut value: Value,
        requested: Option<&ItemCursor>,
    ) -> Result<Value, String> {
        let turns = value["turns"]
            .as_array_mut()
            .ok_or("Missing turns in thread read")?;
        if let Some(requested) = requested {
            turns.retain(|turn| turn["id"] == requested.turn_id);
            if turns.is_empty() {
                return Err("The requested turn is outside this page. Repeat the original cursor and turnLimit.".into());
            }
        }
        for turn in turns {
            let turn_id = turn["id"].as_str().ok_or("Missing turn ID")?.to_owned();
            if let Some(cursor) = self.0.remove(&turn_id) {
                turn["nextItemCursor"] = serde_json::json!(ItemCursor { turn_id, cursor });
            }
        }
        Ok(value)
    }
}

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
