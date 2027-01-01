use super::*;

pub(super) fn decode_sessions(content: &[serde_json::Value]) -> Vec<TaskMention> {
    let Some(data) = content
        .first()
        .and_then(|value| value["text"].as_str())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
    else {
        return Vec::new();
    };
    data["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|peer| {
            let id = Uuid::parse_str(peer["sessionId"].as_str()?).ok()?;
            Some(TaskMention {
                updated_at: None,
                thread_id: format!("claude-{id}"),
                title: format!(
                    "Claude: {} ({})",
                    inert_title(peer["name"].as_str()?),
                    &id.to_string()[30..]
                ),
                label_style: ThreadLabelStyle::Plain,
                cwd: peer["cwd"].as_str()?.to_owned(),
            })
        })
        .collect()
}
