use super::*;
use crate::history_cell::tool_lines;
use crate::terminal_hyperlinks::adaptive_wrap_hyperlink_lines;
use crate::wrapping::RtOptions;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(super) struct Wait {
    pub(super) id: String,
    pub(super) status: CollabAgentToolCallStatus,
    pub(super) start: Option<i64>,
    pub(super) end: Option<i64>,
    pub(super) live: bool,
}

impl Wait {
    pub(super) fn from_item(item: &ThreadItemPayload) -> Option<Self> {
        let ThreadItemPayload::CollabAgentToolCall {
            id,
            tool: CollabAgentTool::Wait,
            status,
            ..
        } = item
        else {
            return None;
        };
        Some(Self {
            id: id.clone(),
            status: status.clone(),
            start: None,
            end: None,
            live: false,
        })
    }

    pub(super) fn label(&self, now: i64) -> String {
        let action = match self.status {
            CollabAgentToolCallStatus::InProgress => "Waiting",
            CollabAgentToolCallStatus::Completed => "Waited",
            CollabAgentToolCallStatus::Failed => "Failed to wait",
            CollabAgentToolCallStatus::Interrupted => "Wait interrupted",
        };
        let end = self.end.or_else(|| self.live.then_some(now));
        let Some((start, end)) = self.start.zip(end).filter(|(s, e)| *s > 0 && e >= s) else {
            return action.to_owned();
        };
        let ms = start.abs_diff(end);
        let time = if ms < 1000 && !self.live {
            format!("{ms}ms")
        } else {
            crate::status_indicator_widget::fmt_elapsed_compact(ms / 1000)
        };
        format!("{action} for {time}")
    }
}

#[derive(Debug)]
pub(crate) struct AgentMessages(Vec<(HyperlinkLine, Option<String>)>);

impl AgentMessages {
    pub(crate) fn new(
        status: &CollabAgentToolCallStatus,
        receivers: &[String],
        states: &HashMap<String, CollabAgentState>,
        metadata: impl Fn(ThreadId) -> AgentMetadata,
    ) -> Self {
        let mut messages = Vec::new();
        let mut extras: Vec<_> = states.keys().filter(|id| !receivers.contains(id)).collect();
        extras.sort_unstable();
        for id in receivers.iter().chain(extras) {
            let mut line = match parse_thread_id(id) {
                Some(id) => agent_label_line(agent_label(id, &metadata(id))),
                None => HyperlinkLine::from(id.clone()),
            };
            let state = states.get(id);
            if let Some(state) = state {
                line.line.push_span(": ".dim());
                line.line
                    .spans
                    .extend(status_summary_spans(&CollabAgentState {
                        status: state.status.clone(),
                        message: Some(String::new()),
                    }));
            }
            messages.push((line, state.and_then(|state| state.message.clone())));
        }
        if states.is_empty() || *status != CollabAgentToolCallStatus::Completed {
            let label = match status {
                CollabAgentToolCallStatus::InProgress => "In progress",
                CollabAgentToolCallStatus::Completed => "Completed",
                CollabAgentToolCallStatus::Failed => "Failed",
                CollabAgentToolCallStatus::Interrupted => "Interrupted",
            };
            messages.insert(0, (label.into(), None));
        }
        Self(messages)
    }

    pub(crate) fn with_wait_target(mut self, any: bool) -> Self {
        if any {
            self.0
                .insert(0, ("Any agent update or new input".into(), None));
        }
        self
    }

    pub(crate) fn lines(&self, width: u16) -> Vec<HyperlinkLine> {
        let mut lines = Vec::new();
        for (label, message) in &self.0 {
            lines.extend(adaptive_wrap_hyperlink_lines(
                std::slice::from_ref(label),
                RtOptions::new(usize::from(width.max(1))),
            ));
            if let Some(message) = message {
                lines.extend(tool_lines(message, width));
            }
        }
        lines
    }
}
