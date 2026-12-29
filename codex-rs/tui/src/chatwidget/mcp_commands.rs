//! [ag] Discover entries asynchronously and read their instructions only on submission.

use super::AppEvent;
use super::ChatWidget;
use super::UserInput;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::McpCommand;
use codex_app_server_protocol::McpCommandListParams;
use codex_app_server_protocol::McpCommandListResponse;
use codex_app_server_protocol::McpCommandResolveParams;
use codex_app_server_protocol::McpCommandResolveResponse;
use codex_app_server_protocol::RequestId;
use uuid::Uuid;

const INSTRUCTIONS_PREFIX: &str = "MCP instructions from ";

// Only MCP commands add text during attachment preparation. The draft comes later.
pub(super) fn split_prepared(
    prepared: Vec<UserInput>,
    items: &mut Vec<UserInput>,
    context: &mut String,
) {
    for item in prepared {
        match item {
            UserInput::Text { text, .. } => context.push_str(&text),
            other => items.push(other),
        }
    }
}

pub(super) fn apply_context(
    items: &mut Vec<UserInput>,
    ide_heading: Option<usize>,
    context: &str,
) -> Option<usize> {
    if context.is_empty() {
        return ide_heading;
    }
    let Some(offset) = ide_heading else {
        return Some(crate::user_prompt::apply_prompt_context_to_user_input(
            context, items,
        ));
    };
    // Share the IDE request heading so task references still precede the draft.
    for item in items {
        if let UserInput::Text {
            text,
            text_elements,
        } = item
        {
            text.insert_str(offset, context);
            for element in text_elements {
                element.byte_range.start += context.len();
                element.byte_range.end += context.len();
            }
            break;
        }
    }
    Some(offset + context.len())
}

// Older turns put each guide in a separate text item before the draft.
// A user can also quote a guide in the draft itself.
pub(super) fn visible_inputs(items: &[UserInput]) -> impl Iterator<Item = &UserInput> {
    let draft = items.iter().enumerate().rev().find_map(|(index, item)| {
        if let UserInput::Text { text, .. } = item {
            Some((index, text))
        } else {
            None
        }
    });
    items.iter().enumerate().filter_map(move |(index, item)| {
        if let Some((last, request)) = draft
            && index < last
            && let UserInput::Text {
                text,
                text_elements,
            } = item
            && text_elements.is_empty()
            && let Some(label) = legacy_command_label(text)
            && crate::mcp_commands::mentions(request).any(|(mention, _)| mention == label)
        {
            return None;
        }
        Some(item)
    })
}

fn legacy_command_label(text: &str) -> Option<String> {
    let text = text.strip_suffix("\n\n")?;
    let guide = text.strip_prefix(INSTRUCTIONS_PREFIX).or_else(|| {
        let (_, body) = text.rsplit_once(crate::user_prompt::REQUEST_HEADING)?;
        body.strip_prefix('\n')?.strip_prefix(INSTRUCTIONS_PREFIX)
    })?;
    let (header, _) = guide.split_once(":\n")?;
    let (server, name) = header.split_once(':')?;
    Some(crate::mcp_commands::command_label(server, name))
}

#[derive(Default)]
pub(super) struct CommandCatalog {
    pub(super) handle: Option<AppServerRequestHandle>,
    pending: Option<Uuid>,
    refresh_again: bool,
}

impl ChatWidget {
    pub(super) fn reset_mcp_commands(&mut self) {
        self.fork.mcp_commands = CommandCatalog::default();
        if self.thread_params_mode != crate::ThreadParamsMode::Cloud {
            self.bottom_pane.set_mcp_commands(Vec::new());
            self.app_event_tx.send(AppEvent::RefreshMcpCommands);
        }
    }

    pub(crate) fn refresh_mcp_commands(&mut self, handle: AppServerRequestHandle) {
        let Some(thread_id) = self.thread_id else {
            return;
        };
        if self.fork.mcp_commands.pending.is_some() {
            self.fork.mcp_commands.refresh_again = true;
            return;
        }
        let request_id = Uuid::new_v4();
        self.fork.mcp_commands.handle = Some(handle.clone());
        self.fork.mcp_commands.pending = Some(request_id);
        let events = self.app_event_tx.clone();
        tokio::spawn(async move {
            let result = handle
                .request_typed::<McpCommandListResponse>(ClientRequest::McpCommandList {
                    request_id: RequestId::String(request_id.to_string()),
                    params: McpCommandListParams {
                        thread_id: thread_id.to_string(),
                    },
                })
                .await
                .map(|response| response.commands)
                .map_err(|err| err.to_string());
            events.send(AppEvent::McpCommandsLoaded { request_id, result });
        });
    }

    pub(crate) fn on_mcp_commands_loaded(
        &mut self,
        request_id: Uuid,
        result: Result<Vec<McpCommand>, String>,
    ) {
        if self.fork.mcp_commands.pending != Some(request_id) {
            return;
        }
        self.fork.mcp_commands.pending = None;
        match result {
            Ok(commands) => {
                self.bottom_pane.set_mcp_commands(commands);
                self.request_redraw();
            }
            Err(error) => tracing::warn!("MCP command discovery failed: {error}"),
        }
        if std::mem::take(&mut self.fork.mcp_commands.refresh_again) {
            self.app_event_tx.send(AppEvent::RefreshMcpCommands);
        }
    }
}

pub(super) async fn resolve(
    handle: &AppServerRequestHandle,
    requests: Vec<McpCommandResolveParams>,
) -> Result<Vec<UserInput>, String> {
    let mut inputs = Vec::new();
    for params in requests {
        let name = format!("{}:{}", params.server, params.name);
        let response = handle
            .request_typed::<McpCommandResolveResponse>(ClientRequest::McpCommandResolve {
                request_id: RequestId::String(Uuid::new_v4().to_string()),
                params,
            })
            .await
            .map_err(|err| format!("Could not load MCP command {name}: {err}"))?;
        inputs.push(UserInput::Text {
            text: format!("{INSTRUCTIONS_PREFIX}{name}:\n{}\n\n", response.text),
            text_elements: Vec::new(),
        });
    }
    Ok(inputs)
}
