use super::recurrence::interval;
use codex_app_server_protocol::McpToolCallStatus;
use codex_app_server_protocol::ThreadItemPayload;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(super) struct Card {
    pub(super) title: String,
    pub(super) schedule: Option<String>,
    pub(super) status: Option<&'static str>,
}

/// Each message keeps its snapshot when a later tool updates the schedule.
#[derive(Clone, Debug, Default)]
pub(crate) struct Cards(Option<Arc<HashMap<String, Card>>>);

#[derive(Default)]
pub(crate) struct Turns(HashMap<String, Cards>);

impl Turns {
    pub(crate) fn record(&mut self, turn: &str, item: &ThreadItemPayload) {
        if let Some(tasks) = tasks(item) {
            self.0.entry(turn.to_owned()).or_default().record(tasks);
        }
    }

    pub(crate) fn snapshot(&self, turn: &str) -> Cards {
        self.0.get(turn).cloned().unwrap_or_default()
    }
}

pub(crate) fn tasks(item: &ThreadItemPayload) -> Option<&[Value]> {
    let ThreadItemPayload::McpToolCall {
        server,
        tool,
        app_context,
        status: McpToolCallStatus::Completed,
        result: Some(result),
        error: None,
        ..
    } = item
    else {
        return None;
    };
    if server != "codex_apps"
        || app_context
            .as_ref()
            .is_some_and(|app| app.connector_id != "connector_openai_automations")
    {
        return None;
    }
    let outer = result.structured_content.as_ref()?;
    let body = outer.get("structuredContent").unwrap_or(outer);
    if outer["isError"] == true
        || body["isError"] == true
        || body["success"] == false
        || body["status"] == "ERROR"
    {
        return None;
    }
    match tool.as_str() {
        "automations.create" | "automations.update" if body["success"] == true => {
            Some(std::slice::from_ref(body.get("automation")?))
        }
        "automations.peek" => Some(body["automations"].as_array()?),
        _ => None,
    }
}

fn label(value: &Value) -> Option<String> {
    let text = crate::history_cell::sanitize_user_text(value.as_str()?.into())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

impl Cards {
    pub(crate) fn record(&mut self, tasks: &[Value]) {
        for task in tasks {
            let Some(id) = task["id"].as_str().filter(|id| !id.trim().is_empty()) else {
                continue;
            };
            let cards = Arc::make_mut(self.0.get_or_insert_with(Arc::default));
            let Some(title) = label(&task["title"]) else {
                cards.remove(id);
                continue;
            };
            let schedule =
                label(&task["display_schedule"]).or_else(|| interval(task["schedule"].as_str()?));
            let status = match task["schedule_status"].as_str() {
                Some("active") => Some("Active"),
                Some("paused") => Some("Paused"),
                Some("finished") => Some("Finished"),
                _ => None,
            };
            cards.insert(
                id.to_owned(),
                Card {
                    title,
                    schedule,
                    status,
                },
            );
        }
    }

    pub(super) fn get(&self, id: &str) -> Option<&Card> {
        self.0.as_ref()?.get(id)
    }
}
