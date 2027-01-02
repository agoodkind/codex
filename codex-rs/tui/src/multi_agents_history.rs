//! Keep the source of unnamed collab rows until background thread discovery can label them.

use super::*;
use crate::history_cell::HistoryCell;
use crate::history_cell::thread_message::Message;

#[derive(Debug)]
pub(crate) struct CollabHistoryCell {
    rendered: Box<dyn HistoryCell>,
    wait: Option<fork::Wait>,
    message: Option<(String, Message)>,
    unresolved: Option<Box<Unresolved>>,
}

#[derive(Debug)]
struct Unresolved {
    item: ThreadItemPayload,
    spawn_request: Option<SpawnRequestSummary>,
    missing: Vec<ThreadId>,
}

pub(crate) fn tool_call_history_cell(
    item: &ThreadItemPayload,
    cached_spawn_request: Option<&SpawnRequestSummary>,
    metadata: impl Fn(ThreadId) -> AgentMetadata,
) -> Option<CollabHistoryCell> {
    let ThreadItemPayload::CollabAgentToolCall { agents_states, .. } = item else {
        return None;
    };
    let mut missing = Vec::new();
    let rendered = render_tool_call(item, cached_spawn_request, |id| {
        let agent = metadata(id);
        if agent.nickname().is_none()
            && agents_states
                .get(&id.to_string())
                .is_none_or(|s| s.status != CollabAgentStatus::NotFound)
        {
            missing.push(id);
        }
        agent
    })?;
    let unresolved = (!missing.is_empty()).then(|| {
        Box::new(Unresolved {
            item: item.clone(),
            spawn_request: cached_spawn_request.cloned(),
            missing,
        })
    });
    Some(CollabHistoryCell {
        wait: fork::Wait::from_item(item),
        message: match item {
            ThreadItemPayload::CollabAgentToolCall {
                id,
                tool: CollabAgentTool::SpawnAgent | CollabAgentTool::SendInput,
                prompt: Some(text),
                ..
            } if !text.trim().is_empty() => {
                let title = rendered.display_hyperlink_lines(0).into_iter().next()?;
                Some((
                    id.clone(),
                    Message {
                        title,
                        body: text.clone(),
                    },
                ))
            }
            _ => None,
        },
        rendered: Box::new(rendered.with_source(item, metadata)),
        unresolved,
    })
}

pub(super) fn activity_history_cell(
    item: &ThreadItemPayload,
    metadata: impl Fn(ThreadId) -> AgentMetadata,
) -> Option<CollabHistoryCell> {
    use codex_protocol::items::SubAgentActivityMessage;
    let (title, missing) = identity::activity(item, metadata)?;
    let ThreadItemPayload::SubAgentActivity {
        id,
        message,
        agent_path,
        kind,
        ..
    } = item
    else {
        return None;
    };
    let body = match message {
        Some(SubAgentActivityMessage::Sent(text) | SubAgentActivityMessage::Received(text))
            if !text.trim().is_empty() =>
        {
            text.clone()
        }
        _ if *kind == SubAgentActivityKind::Interrupted => format!("Task: `{agent_path}`"),
        _ => format!("Task: `{agent_path}`\n\nMessage text unavailable."),
    };
    let message = Some((
        id.clone(),
        Message {
            title: title.clone(),
            body,
        },
    ));
    let rendered = collab_event(title, Vec::new());
    Some(CollabHistoryCell {
        rendered: Box::new(rendered),
        wait: None,
        message,
        unresolved: missing.map(|id| {
            Box::new(Unresolved {
                item: item.clone(),
                spawn_request: None,
                missing: vec![id],
            })
        }),
    })
}

impl CollabHistoryCell {
    pub(crate) fn timed_wait(
        item: &ThreadItemPayload,
        start: Option<i64>,
        end: Option<i64>,
        live: bool,
        metadata: impl Fn(ThreadId) -> AgentMetadata,
    ) -> Option<Self> {
        if !matches!(
            item,
            ThreadItemPayload::CollabAgentToolCall {
                tool: CollabAgentTool::Wait,
                ..
            }
        ) {
            return None;
        }
        let mut cell = tool_call_history_cell(item, None, metadata)?;
        let wait = cell.wait.as_mut()?;
        wait.start = start;
        wait.end = end;
        wait.live = live && wait.status == CollabAgentToolCallStatus::InProgress;
        Some(cell)
    }

    pub(crate) fn chat_message(&self) -> Option<&Message> {
        self.message.as_ref().map(|(_, message)| message)
    }

    pub(crate) fn wait(&self) -> Option<(&str, bool)> {
        self.wait.as_ref().map(|wait| (wait.id.as_str(), wait.live))
    }

    pub(crate) fn summary_ids(&self) -> Vec<String> {
        if let Some((id, _)) = &self.message {
            return vec![format!("agent-message:{id}")];
        }
        self.wait()
            .map(|(id, _)| vec![format!("wait:{id}")])
            .unwrap_or_default()
    }

    pub(crate) fn needs_names(&self) -> bool {
        self.unresolved.is_some()
    }

    pub(crate) fn refreshed(&self, metadata: impl Fn(ThreadId) -> AgentMetadata) -> Option<Self> {
        let source = self.unresolved.as_ref()?;
        if !source
            .missing
            .iter()
            .any(|id| metadata(*id).nickname().is_some())
        {
            return None;
        }
        if matches!(source.item, ThreadItemPayload::SubAgentActivity { .. }) {
            return activity_history_cell(&source.item, metadata);
        }
        let mut cell =
            tool_call_history_cell(&source.item, source.spawn_request.as_ref(), metadata)?;
        cell.wait.clone_from(&self.wait);
        Some(cell)
    }
}

impl HistoryCell for CollabHistoryCell {
    fn tool_details(
        &self,
        index: usize,
        width: u16,
        input: bool,
    ) -> Option<crate::history_cell::ToolDetails> {
        self.rendered.tool_details(index, width, input)
    }

    fn tool_call_labels(&self) -> Vec<String> {
        if let Some(message) = self.chat_message() {
            return vec![message.heading()];
        }
        if let Some(wait) = &self.wait {
            return vec![wait.label(chrono::Utc::now().timestamp_millis())];
        }
        self.rendered.tool_call_labels()
    }

    fn tool_summary_names(&self) -> Vec<String> {
        if self.wait.is_some() || self.message.is_some() {
            return self.tool_call_labels();
        }
        self.rendered.tool_summary_names()
    }

    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.rendered.display_lines(width)
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.rendered.display_hyperlink_lines(width)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.rendered.transcript_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.rendered.raw_lines()
    }
}
