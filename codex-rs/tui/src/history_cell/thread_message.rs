//! [ag] Attribute local Codex messages without changing their input or output.
use super::HistoryCell;
use crate::terminal_hyperlinks::HyperlinkLine;
use codex_protocol::ThreadId;
use codex_utils_cli::sanitize_terminal_text;
use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub(crate) struct Message {
    pub(crate) title: HyperlinkLine,
    pub(crate) body: String,
}

impl Message {
    pub(super) fn chat(id: ThreadId, action: &str, label: String, body: String) -> Self {
        Self {
            title: crate::multi_agents::identity::chat_heading(
                Some(id),
                action,
                label,
                None,
                false,
            ),
            body,
        }
    }

    pub(crate) fn heading(&self) -> String {
        self.title
            .line
            .spans
            .iter()
            .skip(1)
            .map(|span| span.content.as_ref())
            .collect()
    }

    pub(crate) fn from_cell(cell: &dyn HistoryCell) -> Option<&Self> {
        let any = cell.as_any();
        if let Some(agent) = any.downcast_ref::<crate::multi_agents::CollabHistoryCell>() {
            return agent.chat_message();
        }
        if let Some(sent) = any.downcast_ref::<super::McpToolCallCell>() {
            return sent.chat_message();
        }
        any.downcast_ref::<super::DeliveredPromptCell>()?
            .chat_message()
    }
}

// Temporary chats can have a display name without a saved index entry.
static LIVE_TITLES: LazyLock<Mutex<HashMap<ThreadId, String>>> = LazyLock::new(Mutex::default);

pub(crate) fn remember_title(id: ThreadId, title: Option<&str>) {
    let mut titles = LIVE_TITLES.lock().expect("chat title lock");
    if let Some(title) = title.filter(|name| !name.trim().is_empty()) {
        titles.insert(id, title.to_owned());
    } else {
        titles.remove(&id);
    }
}

pub(super) fn peer(raw: &str) -> Option<(ThreadId, String)> {
    let id = ThreadId::from_string(raw).ok()?;
    let home = codex_utils_home_dir::find_codex_home().ok();
    Some((id, display_name(home.as_ref().map(|p| p.as_path()), id)))
}

fn display_name(home: Option<&Path>, id: ThreadId) -> String {
    let name = home.and_then(|dir| match codex_rollout::message_thread_title(dir, &id) {
        Ok(title) => title,
        Err(error) => {
            tracing::warn!(%error,"could not read the thread title for a message");
            None
        }
    });
    if let Some(name) = name.or_else(|| {
        LIVE_TITLES
            .lock()
            .expect("chat title lock")
            .get(&id)
            .cloned()
    }) {
        let text = sanitize_terminal_text(name.into())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if !text.is_empty() {
            return text;
        }
    }
    let id = id.to_string();
    format!("thread …{}", &id[id.len() - 8..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_cell::DeliveredPromptCell;
    use crate::history_cell::HistoryCell;
    use codex_app_server_protocol::FunctionCallOutputKind;
    use codex_app_server_protocol::ThreadItemPayload;
    use codex_protocol::models::FunctionCallOutputBody;

    #[test]
    fn ag_thread_message_preserves_received_body_and_creation_attribution() {
        let id = ThreadId::new().to_string();
        let item = |name: &str| ThreadItemPayload::FunctionCallOutput {
            id: "item".into(),
            is_steer: false,
            namespace: Some("codex_threads".into()),
            name: name.into(),
            kind: Some(FunctionCallOutputKind::Delegation),
            output: FunctionCallOutputBody::Text(format!(
                "<codex_delegation>\n  <source_thread_id>{id}</source_thread_id>\n  <input>Build &amp; test</input>\n</codex_delegation>"
            )),
        };
        let received =
            DeliveredPromptCell::from_tool_output(&item("send_message_to_thread")).unwrap();
        let lines = received.raw_lines();
        assert_eq!(
            lines[0].to_string(),
            format!("Received message from {}", peer(&id).unwrap().1)
        );
        assert_eq!(lines[1].to_string(), "Build & test");
        let initial = DeliveredPromptCell::from_tool_output(&item("create_thread")).unwrap();
        assert!(
            initial.raw_lines()[0]
                .to_string()
                .starts_with("Sent by Codex from task")
        );
    }
    #[tokio::test]
    async fn ag_thread_message_uses_latest_indexed_title() {
        let home = tempfile::tempdir().unwrap();
        let id = ThreadId::new();
        let title = || display_name(Some(home.path()), id);
        assert!(title().starts_with("thread …"));
        remember_title(id, Some("temporary chat"));
        assert_eq!(title(), "temporary chat");
        remember_title(id, None);
        for name in ["first", "release\nreview"] {
            codex_rollout::append_thread_name(home.path(), id, name)
                .await
                .unwrap();
        }
        assert_eq!(title(), "release review");
    }
}
