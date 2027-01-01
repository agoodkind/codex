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

// [ag] Keep prompt preparation and replay separate from command discovery.
mod composition;
mod replay;

use composition::INSTRUCTIONS_PREFIX;
pub(super) use composition::apply_context;
pub(super) use composition::split_prepared;
pub(super) use replay::visible_inputs;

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
