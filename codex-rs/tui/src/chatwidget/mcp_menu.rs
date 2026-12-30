//! [ag] Keep MCP management and asynchronous results in the requesting editor.
use super::ChatWidget;
use crate::app_event::AppEvent;
use crate::app_event_sender::AppEventSender;
use codex_app_server_client::AppServerRequestHandle;
use codex_app_server_protocol::ClientRequest;
use codex_app_server_protocol::McpCommand;
use codex_app_server_protocol::McpCommandListParams;
use codex_app_server_protocol::McpCommandListResponse;
use codex_app_server_protocol::McpManageAction as Action;
use codex_app_server_protocol::McpManageParams;
use codex_app_server_protocol::McpManageResponse;
use codex_app_server_protocol::McpManageTarget as Target;
use codex_app_server_protocol::McpManagedServer as Server;
use codex_app_server_protocol::McpServerConnectionStatus as Status;
use codex_app_server_protocol::McpServerRefreshResponse;
use codex_app_server_protocol::McpServerStatus;
use codex_app_server_protocol::McpServerStatusDetail;
use codex_app_server_protocol::RequestId;
use codex_app_server_protocol::SkillsListParams;
use codex_app_server_protocol::SkillsListResponse;
use codex_protocol::ThreadId;
use uuid::Uuid;

mod render;

const ROOT: &str = "mcp-servers";
const DETAIL: &str = "mcp-server";
const USAGE: &str = "Use /mcp, /mcp verbose, /mcp login <name> [--environment <id>], or /mcp enable|disable|reconnect <name|all>.";

#[derive(Default)]
pub(super) struct Menu {
    rows: Vec<Server>,
    statuses: Vec<McpServerStatus>,
    commands: Vec<McpCommand>,
    selected: Option<Target>,
    notice: Option<String>,
    pending: Option<Uuid>,
    refresh_again: bool,
    busy: bool,
    skills: Option<Uuid>,
}

#[derive(Clone, Debug)]
pub(crate) enum Intent {
    Open(Target),
    Browse(Target, Page),
    Confirm(Action, Vec<Target>),
    Run(Action, Vec<Target>),
    Refresh,
    Typed(Action, String),
    Reload(bool),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Page {
    Tools,
    Resources,
    Commands,
    Diagnostics,
}

#[derive(Debug)]
pub(crate) enum Event {
    Names(Uuid),
    Intent(Intent),
    Listed(Uuid, Result<Vec<Server>, String>),
    Inventory(
        Uuid,
        Result<Vec<McpServerStatus>, String>,
        Result<Vec<McpCommand>, String>,
    ),
    Completed(Result<McpManageResponse, String>),
    Skills(Uuid, std::path::PathBuf, Result<SkillsListResponse, String>),
}

fn send(tx: &AppEventSender, event: Event) {
    tx.send(AppEvent::McpMenu(Box::new(event)));
}

fn id() -> RequestId {
    RequestId::String(Uuid::new_v4().to_string())
}

async fn manage(
    handle: &AppServerRequestHandle,
    thread: ThreadId,
    action: Action,
    targets: Vec<Target>,
) -> Result<McpManageResponse, String> {
    handle
        .request_typed(ClientRequest::McpServerManage {
            request_id: id(),
            params: McpManageParams {
                thread_id: thread.to_string(),
                action,
                targets,
            },
        })
        .await
        .map_err(|e| e.to_string())
}

fn needs_attention(status: Option<Status>) -> bool {
    matches!(
        status,
        Some(Status::Failed | Status::AuthenticationRequired | Status::Cancelled)
    )
}

impl Menu {
    fn targets(&self, action: Action, name: &str) -> Result<Vec<Target>, String> {
        let all = name == "all";
        let targets: Vec<_> = self
            .rows
            .iter()
            .filter(|row| {
                if !all {
                    return row.target.name == name;
                }
                match action {
                    Action::Reconnect | Action::ReconnectLoaded => {
                        row.enabled && needs_attention(row.status) && !row.enterprise
                    }
                    Action::EnableProject => !row.enabled && row.restriction.is_none(),
                    Action::DisableProject => row.enabled && row.restriction.is_none(),
                    _ => false,
                }
            })
            .map(|row| row.target.clone())
            .collect();
        if targets.is_empty() {
            return Err(if all {
                "There are no matching servers.".into()
            } else {
                format!("Unknown MCP server {name}. Open /mcp to choose a server.")
            });
        }
        if !all && targets.len() != 1 {
            return Err(format!(
                "Multiple servers use {name}. Select the environment in /mcp."
            ));
        }
        Ok(targets)
    }

    fn status(&self, t: &Target) -> Option<&McpServerStatus> {
        self.statuses.iter().find(|s| {
            s.name == t.name && s.environment_id == t.environment_id && s.plugin_id == t.plugin_id
        })
    }
}

impl ChatWidget {
    pub(super) fn open_mcp_menu(&mut self, args: &str) {
        let intent = if args.is_empty() {
            self.fork.mcp_menu.selected = None;
            self.fork.mcp_menu.notice = Some("Loading servers...".into());
            self.bottom_pane
                .show_selection_view(self.fork.mcp_menu.panel());
            Intent::Refresh
        } else {
            let Some((verb, name)) = args.split_once(char::is_whitespace) else {
                self.add_error_message(USAGE.into());
                return;
            };
            let action = match verb.to_ascii_lowercase().as_str() {
                "enable" => Action::EnableProject,
                "disable" => Action::DisableProject,
                "reconnect" => Action::Reconnect,
                _ => {
                    self.add_error_message(USAGE.into());
                    return;
                }
            };
            Intent::Typed(action, name.trim().to_owned())
        };
        send(&self.app_event_tx, Event::Intent(intent));
    }

    pub(super) fn reload_catalog(&mut self, arg: &str) {
        let skills = match arg.to_ascii_lowercase().as_str() {
            "skills" => true,
            "mcp" => false,
            _ => {
                self.add_error_message("Use /reload skills or /reload mcp.".into());
                return;
            }
        };
        send(&self.app_event_tx, Event::Intent(Intent::Reload(skills)));
    }

    pub(super) fn refresh_open_mcp_menu(&mut self) {
        if self
            .bottom_pane
            .selected_index_for_present_view(ROOT)
            .is_some()
        {
            send(&self.app_event_tx, Event::Intent(Intent::Refresh));
        }
    }

    fn menu_message(&mut self, text: String, error: bool) {
        self.fork.mcp_menu.notice = Some(text.clone());
        if error {
            self.add_error_message(text)
        } else {
            self.add_info_message(text, None)
        }
        self.redraw_mcp_menu();
    }

    pub(crate) fn handle_mcp_menu(&mut self, event: Event, handle: AppServerRequestHandle) {
        let Some(thread) = self.thread_id() else {
            self.add_error_message("MCP management requires an active chat.".into());
            return;
        };
        let tx = self.app_event_tx.clone();
        match event {
            Event::Names(request_id) => {
                tokio::spawn(async move {
                    let names = manage(&handle, thread, Action::List, vec![])
                        .await
                        .map(|response| {
                            let mut names: Vec<_> = response
                                .servers
                                .into_iter()
                                .map(|server| server.target.name)
                                .filter(|name| !name.is_empty() && !name.contains(char::is_control))
                                .collect();
                            names.push("all".to_owned());
                            names.sort();
                            names.dedup();
                            names
                        })
                        .ok();
                    tx.send(AppEvent::McpServerNamesLoaded { request_id, names });
                });
            }
            Event::Intent(Intent::Refresh) => {
                let menu = &mut self.fork.mcp_menu;
                if menu.pending.is_some() {
                    menu.refresh_again = true;
                    return;
                }
                let request = Uuid::new_v4();
                menu.pending = Some(request);
                tokio::spawn(async move {
                    let rows = manage(&handle, thread, Action::List, vec![])
                        .await
                        .map(|response| response.servers);
                    let failed = rows.is_err();
                    send(&tx, Event::Listed(request, rows));
                    if failed {
                        return;
                    }
                    let inventory = crate::app::background_requests::fetch_all_mcp_server_statuses(
                        handle.clone(),
                        McpServerStatusDetail::Full,
                        Some(thread),
                    );
                    let catalog = handle.request_typed::<McpCommandListResponse>(
                        ClientRequest::McpCommandList {
                            request_id: id(),
                            params: McpCommandListParams {
                                thread_id: thread.to_string(),
                            },
                        },
                    );
                    let (statuses, commands) = tokio::join!(inventory, catalog);
                    send(
                        &tx,
                        Event::Inventory(
                            request,
                            statuses.map_err(|e| e.to_string()),
                            commands.map(|c| c.commands).map_err(|e| e.to_string()),
                        ),
                    );
                });
            }
            Event::Listed(request, result) => {
                let menu = &mut self.fork.mcp_menu;
                if menu.pending != Some(request) {
                    return;
                }
                match result {
                    Ok(mut rows) => {
                        rows.sort_by(|a, b| {
                            (&a.source, &a.target.name, &a.target.environment_id).cmp(&(
                                &b.source,
                                &b.target.name,
                                &b.target.environment_id,
                            ))
                        });
                        menu.rows = rows;
                        menu.statuses.clear();
                        menu.commands.clear();
                        menu.notice = Some("Checking tools and authentication...".into());
                    }
                    Err(e) => {
                        menu.pending = None;
                        menu.refresh_again = false;
                        menu.rows.clear();
                        menu.notice = Some(format!(
                            "Cannot manage MCP servers: {e}. Use /mcp verbose for the inventory."
                        ));
                    }
                }
                self.redraw_mcp_menu();
            }
            Event::Inventory(request, statuses, commands) => {
                let menu = &mut self.fork.mcp_menu;
                if menu.pending != Some(request) {
                    return;
                }
                menu.pending = None;
                menu.notice = None;
                match statuses {
                    Ok(statuses) => {
                        menu.statuses = statuses;
                        for row in &mut menu.rows {
                            if let Some(status) = menu.statuses.iter().find(|s| {
                                s.name == row.target.name
                                    && s.environment_id == row.target.environment_id
                                    && s.plugin_id == row.target.plugin_id
                            }) {
                                row.status = status.runtime_status.or(row.status);
                            }
                        }
                    }
                    Err(error) => menu.notice = Some(format!("Could not list tools: {error}")),
                }
                match commands {
                    Ok(commands) => menu.commands = commands,
                    Err(error) => {
                        menu.notice = Some(format!("Could not list prompts and skills: {error}"))
                    }
                }
                let refresh = std::mem::take(&mut menu.refresh_again);
                self.redraw_mcp_menu();
                if refresh {
                    self.refresh_open_mcp_menu();
                }
            }
            Event::Intent(Intent::Open(target)) => {
                self.fork.mcp_menu.selected = Some(target);
                self.bottom_pane
                    .show_selection_view(self.fork.mcp_menu.detail(thread));
            }
            Event::Intent(Intent::Browse(target, page)) => {
                self.bottom_pane
                    .show_selection_view(self.fork.mcp_menu.browse(&target, page));
            }
            Event::Intent(Intent::Confirm(action, targets)) => {
                self.bottom_pane
                    .show_selection_view(self.fork.mcp_menu.confirm(action, targets));
            }
            Event::Intent(Intent::Reload(true)) => {
                if self.thread_params_mode == crate::ThreadParamsMode::Cloud {
                    self.refresh_skills_for_current_cwd(true);
                    return;
                }
                let request = Uuid::new_v4();
                self.fork.mcp_menu.skills = Some(request);
                let cwd = self.session_cwd().to_path_buf();
                tokio::spawn(async move {
                    let result = handle
                        .request_typed::<SkillsListResponse>(ClientRequest::SkillsList {
                            request_id: id(),
                            params: SkillsListParams {
                                cwds: vec![cwd.clone()],
                                force_reload: true,
                            },
                        })
                        .await
                        .map_err(|e| e.to_string());
                    send(&tx, Event::Skills(request, cwd, result));
                });
            }
            Event::Skills(request, cwd, result) => {
                if self.fork.mcp_menu.skills != Some(request)
                    || self.session_cwd().to_path_buf() != cwd
                {
                    return;
                }
                self.fork.mcp_menu.skills = None;
                match result {
                    Ok(response) if response.data.iter().any(|entry| entry.cwd == cwd) => {
                        let errors = self.set_skills_from_response(response);
                        if errors.is_empty() {
                            self.add_info_message(
                                "Reloaded skills for this directory.".into(),
                                None,
                            );
                        }
                        for error in errors {
                            self.add_error_message(format!(
                                "Could not load skill at {}: {}",
                                error.path.display(),
                                error.message
                            ));
                        }
                    }
                    Ok(_) => self.add_error_message(
                        "Skill reload did not return the current directory.".into(),
                    ),
                    Err(e) => self.add_error_message(format!("Could not reload skills: {e}")),
                }
            }
            Event::Intent(intent) => {
                if self.fork.mcp_menu.busy {
                    self.add_error_message("Wait for the MCP operation to finish.".into());
                    return;
                }
                self.fork.mcp_menu.busy = true;
                tokio::spawn(async move {
                    let result = run(intent, &handle, thread).await;
                    send(&tx, Event::Completed(result));
                });
            }
            Event::Completed(result) => {
                self.fork.mcp_menu.busy = false;
                match result {
                    Ok(response) => {
                        for message in response.messages {
                            self.menu_message(message, false);
                        }
                        for error in response.errors {
                            self.menu_message(error, true);
                        }
                    }
                    Err(e) => self.menu_message(format!("MCP operation failed: {e}"), true),
                }
                tx.send(AppEvent::RefreshMcpCommands);
                self.refresh_open_mcp_menu();
            }
        }
    }
}

async fn run(
    intent: Intent,
    handle: &AppServerRequestHandle,
    thread: ThreadId,
) -> Result<McpManageResponse, String> {
    match intent {
        Intent::Reload(false) => {
            handle
                .request_typed::<McpServerRefreshResponse>(ClientRequest::McpServerRefresh {
                    request_id: id(),
                    params: None,
                })
                .await
                .map_err(|e| e.to_string())?;
            Ok(McpManageResponse{servers:vec![],messages:vec!["Reloaded MCP configuration for all loaded chats. Check /mcp for connection status.".into()],errors:vec![]})
        }
        Intent::Typed(action, name) => {
            let response = manage(handle, thread, Action::List, vec![]).await?;
            let menu = Menu {
                rows: response.servers,
                ..Default::default()
            };
            manage(handle, thread, action, menu.targets(action, &name)?).await
        }
        Intent::Run(action, targets) => manage(handle, thread, action, targets).await,
        _ => Err(USAGE.to_owned()),
    }
}
