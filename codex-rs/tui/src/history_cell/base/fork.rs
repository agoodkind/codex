use super::HistoryCell;
use super::LabeledToolCell;
use crate::history_cell::ToolDetails;
use crate::history_cell::mcp::tool_content;
use crate::history_cell::tool_lines;
use crate::multi_agents::AgentMessages;
use crate::multi_agents::AgentMetadata;
use codex_app_server_protocol::McpToolCallStatus;
use codex_app_server_protocol::ThreadItemPayload;
use codex_protocol::ThreadId;
use serde_json::Value;

pub(super) enum ToolSource {
    Command {
        command: String,
        missing: bool,
    },
    Mcp {
        arguments: Value,
        pending: bool,
    },
    Agent {
        prompt: Option<String>,
        replies: AgentMessages,
    },
}

impl std::fmt::Debug for ToolSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Command { .. } => "Command",
            Self::Mcp { .. } => "Mcp",
            Self::Agent { .. } => "Agent",
        })
    }
}

impl<C: HistoryCell> LabeledToolCell<C> {
    pub(crate) fn with_source(
        mut self,
        item: &ThreadItemPayload,
        metadata: impl Fn(ThreadId) -> AgentMetadata,
    ) -> Self {
        self.source = Some(Box::new(match item {
            ThreadItemPayload::CommandExecution {
                command,
                aggregated_output,
                ..
            } => ToolSource::Command {
                command: command.clone(),
                missing: aggregated_output.is_none(),
            },
            ThreadItemPayload::McpToolCall {
                arguments, status, ..
            } => ToolSource::Mcp {
                arguments: arguments.clone(),
                pending: *status == McpToolCallStatus::InProgress,
            },
            ThreadItemPayload::CollabAgentToolCall {
                tool,
                status,
                receiver_thread_ids,
                prompt,
                agents_states,
                ..
            } => ToolSource::Agent {
                prompt: prompt.clone(),
                replies: AgentMessages::new(status, receiver_thread_ids, agents_states, metadata)
                    .with_wait_target(
                        *tool == codex_app_server_protocol::CollabAgentTool::Wait
                            && receiver_thread_ids.is_empty()
                            && agents_states.is_empty(),
                    ),
            },
            _ => return self,
        }));
        self
    }
}

impl ToolSource {
    pub(super) fn render(&self, cell: &dyn HistoryCell, width: u16, input: bool) -> ToolDetails {
        let text = |source: &str| {
            if input {
                tool_lines(source, width)
            } else {
                Vec::new()
            }
        };
        match self {
            Self::Command { command, missing } => {
                // The historical fallback stores the command first, then its status and output.
                let mut output: Vec<_> = cell
                    .transcript_hyperlink_lines(width)
                    .into_iter()
                    .skip(1)
                    .collect();
                if output.len() == 1 {
                    output.extend(tool_lines(
                        if *missing {
                            "(output unavailable)"
                        } else {
                            "(no output)"
                        },
                        width,
                    ));
                }
                ToolDetails {
                    output,
                    input: Some(text(command)),
                }
            }
            Self::Mcp { arguments, pending } => ToolDetails {
                output: tool_lines(
                    if *pending {
                        "In progress at last update"
                    } else {
                        "(result unavailable)"
                    },
                    width,
                ),
                input: tool_content::arguments(Some(arguments), width, input),
            },
            Self::Agent { prompt, replies } => ToolDetails {
                output: replies.lines(width),
                input: prompt
                    .as_deref()
                    .filter(|prompt| !prompt.is_empty())
                    .map(text),
            },
        }
    }
}
