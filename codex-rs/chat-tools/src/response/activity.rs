//! [ag] Reduce output before dropping any activity from a thread read.
use super::MAX_RESPONSE_BYTES;
use serde_json::Value;
use serde_json::json;

pub(super) fn fit(mut value: Value) -> Result<String, String> {
    value["thread"] = json!({"id":value["thread"]["id"],"status":value["thread"]["status"]});
    let turns = value["turns"].as_array_mut().expect("checked by serialize");
    for turn in turns {
        turn["truncated"] = json!(true);
        let Some(items) = turn["items"].as_array_mut() else {
            continue;
        };
        for item in items.iter_mut() {
            if let Some(fields) = item.as_object_mut() {
                for key in ["arguments", "changes", "content", "summary"] {
                    if fields.get(key).is_some_and(|v| v.to_string().len() > 512) {
                        fields.remove(key);
                        fields.insert("truncated".into(), json!(true));
                    }
                }
            }
        }
    }
    // Preserve a complete final answer when shortening command output suffices.
    for limit in [None, Some(1024), Some(256), Some(64), Some(0)] {
        if let Some(limit) = limit {
            shorten(&mut value, limit, false);
        }
        let text = value.to_string();
        if text.len() <= MAX_RESPONSE_BYTES {
            return Ok(text);
        }
    }
    for limit in [1024, 512, 256, 128, 64] {
        shorten(&mut value, limit, true);
        let text = value.to_string();
        if text.len() <= MAX_RESPONSE_BYTES {
            return Ok(text);
        }
    }
    // Each earlier page ends immediately before the first visible item.
    for keep in [8, 4, 2, 1] {
        for turn in value["turns"].as_array_mut().expect("turns") {
            let Some(items) = turn["items"].as_array_mut() else {
                continue;
            };
            if items.len() <= keep {
                continue;
            }
            items.drain(..items.len() - keep);
            let first = items[0]["id"]
                .as_str()
                .ok_or("Missing activity ID")?
                .to_owned();
            turn["nextItemCursor"] = json!({"turnId":turn["id"], "cursor":first});
        }
        let text = value.to_string();
        if text.len() <= MAX_RESPONSE_BYTES {
            return Ok(text);
        }
    }
    Err("Activity metadata exceeds the read limit. Request one turn at a time.".into())
}

fn shorten(value: &mut Value, limit: usize, include_messages: bool) {
    match value {
        Value::Object(fields) => {
            let output = fields.contains_key("truncated") && !fields.contains_key("type");
            let mut changed = false;
            for (key, field) in fields.iter_mut() {
                if key == "text" && (output || include_messages)
                    || include_messages && matches!(key.as_str(), "command" | "message" | "prompt")
                {
                    if let Some(text) = field.as_str()
                        && text.chars().count() > limit
                    {
                        *field = json!(text.chars().take(limit).collect::<String>());
                        changed = true;
                    }
                } else {
                    shorten(field, limit, include_messages);
                }
            }
            if changed {
                fields.insert("truncated".into(), json!(true));
            }
        }
        Value::Array(values) => {
            for element in values {
                shorten(element, limit, include_messages);
            }
        }
        _ => {}
    }
}
