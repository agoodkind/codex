//! [ag] Keep each parent panel open while inspecting a server.
use super::*;
use crate::bottom_pane::PickerSurface;
use crate::bottom_pane::SearchMode;
use crate::bottom_pane::SelectionItem as Item;
use crate::bottom_pane::SelectionTab;
use crate::bottom_pane::SelectionViewParams as Panel;
use codex_app_server_protocol::McpAuthStatus;
use crossterm::event::KeyCode;
use ratatui::widgets::Paragraph;

fn button(name: impl Into<String>, intent: Intent) -> Item {
    Item {
        name: name.into(),
        actions: vec![Box::new(move |tx| send(tx, Event::Intent(intent.clone())))],
        ..Default::default()
    }
}

fn info(name: impl Into<String>, description: impl Into<String>) -> Item {
    let name = name.into();
    let description = description.into();
    Item {
        search_value: Some(format!("{name} {description}")),
        name,
        description: Some(description),
        ..Default::default()
    }
}

fn panel(title: &str, subtitle: String, items: Vec<Item>) -> Panel {
    Panel {
        title: Some(title.to_string()),
        subtitle: Some(subtitle),
        items,
        picker_surface: PickerSurface::Panel,
        max_visible_rows: 16,
        is_searchable: true,
        search_mode: SearchMode::OnDemand(crate::key_hint::plain(KeyCode::Char('/'))),
        footer_hint: Some("Enter Select   / Search   Esc Back".into()),
        ..Default::default()
    }
}

fn state(row: &Server) -> &'static str {
    if !row.enabled {
        return "Disabled";
    }
    match row.status {
        Some(Status::Connected) => "Connected",
        Some(Status::Starting) => "Connecting",
        Some(Status::AuthenticationRequired) => "Needs sign-in",
        Some(Status::Failed) => "Failed",
        Some(Status::Cancelled) => "Canceled",
        Some(Status::Disabled) => "Disabled",
        Some(Status::NotStarted) => "Not started",
        None => "Unknown",
    }
}

fn label(t: &Target) -> String {
    if let Some(env) = &t.environment_id {
        format!("{} ({env})", t.name)
    } else {
        t.name.clone()
    }
}

fn policy(enabled: Option<bool>) -> &'static str {
    match enabled {
        Some(true) => "Enabled",
        Some(false) => "Disabled",
        None => "Inherit",
    }
}

impl Menu {
    fn rows_for(&self, tab: &str) -> Vec<Item> {
        let mut items = vec![];
        for row in &self.rows {
            let t = &row.target;
            if match tab {
                "Connected" => row.status != Some(Status::Connected) || !row.enabled,
                "Needs attention" => !needs_attention(row.status) && row.restriction.is_none(),
                "Disabled" => row.enabled,
                _ => false,
            } {
                continue;
            }
            let count = self
                .status(t)
                .filter(|_| row.enabled)
                .map(|s| format!("   {} tools", s.tools.len()))
                .unwrap_or_default();
            let mut item = button(label(t), Intent::Open(t.clone()));
            item.category_tag = Some(row.source.clone());
            item.description = Some(format!("{}{count}", state(row)));
            item.search_value = Some(format!(
                "{} {} {} {}",
                label(t),
                row.source,
                state(row),
                t.plugin_id.as_deref().unwrap_or_default()
            ));
            item.selected_note = row.restriction.clone().or_else(|| t.plugin_id.clone());
            items.push(item);
        }
        items
    }

    pub(super) fn panel(&self) -> Panel {
        let mut params = panel("MCP servers", String::new(), vec![]);
        params.view_id = Some(ROOT);
        params.search_items = self.rows_for("All");
        params.footer_hint = Some("Left/Right Switch   Enter Manage   / Search   Esc Close".into());
        for title in ["All", "Connected", "Needs attention", "Disabled", "Actions"] {
            let mut items = self.rows_for(title);
            if title == "Actions" {
                items = vec![
                    button("Refresh status", Intent::Refresh),
                    button(
                        "Reload MCP configuration for all loaded chats",
                        Intent::Reload(false),
                    ),
                ];
                for (name, action) in [
                    ("Retry failed servers in this chat", Action::Reconnect),
                    (
                        "Retry failed servers across loaded chats",
                        Action::ReconnectLoaded,
                    ),
                    ("Enable all in this project", Action::EnableProject),
                    ("Disable all in this project", Action::DisableProject),
                ] {
                    if let Ok(targets) = self.targets(action, "all") {
                        items.push(button(name, Intent::Confirm(action, targets)))
                    }
                }
            }
            if items.is_empty() {
                items.push(button("Refresh status", Intent::Refresh))
            }
            params.tabs.push(SelectionTab {
                id: title.into(),
                label: title.into(),
                header: Box::new(Paragraph::new(format!(
                    "MCP servers   {}",
                    self.notice
                        .clone()
                        .unwrap_or_else(|| { format!("{} configured", self.rows.len()) })
                ))),
                items,
            });
        }
        params
    }

    pub(super) fn detail(&self, thread: ThreadId) -> Panel {
        let Some(row) = self
            .rows
            .iter()
            .find(|s| Some(&s.target) == self.selected.as_ref())
        else {
            return Panel {
                view_id: Some(DETAIL),
                ..panel(
                    "Server changed",
                    "Press Esc and select the server again.".into(),
                    vec![],
                )
            };
        };
        let t = &row.target;
        let status = self.status(t);
        let auth = status.map(|s| s.auth_status.clone());
        let mut items = vec![];
        for (title, page) in [
            ("View tools", Page::Tools),
            ("View prompts and skills", Page::Commands),
            ("View resources", Page::Resources),
            ("Configuration and diagnostics", Page::Diagnostics),
        ] {
            if row.enabled || matches!(page, Page::Diagnostics) {
                items.push(button(title, Intent::Browse(t.clone(), page)));
            }
        }
        if row.enabled && !row.enterprise {
            items.push(button(
                "Reconnect in this chat",
                Intent::Run(Action::Reconnect, vec![t.clone()]),
            ));
            items.push(button(
                "Reconnect in all loaded chats",
                Intent::Confirm(Action::ReconnectLoaded, vec![t.clone()]),
            ));
        }
        if row.oauth
            && !matches!(
                auth,
                Some(McpAuthStatus::BearerToken | McpAuthStatus::Unsupported)
            )
        {
            let signed_in = matches!(auth, Some(McpAuthStatus::OAuth));
            let target = t.clone();
            items.push(Item {
                name: if signed_in {
                    "Re-authenticate"
                } else {
                    "Authenticate"
                }
                .into(),
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::StartMcpLogin {
                        name: target.name.clone(),
                        environment_id: target.environment_id.clone(),
                        thread_id: thread,
                    })
                })],
                ..Default::default()
            });
            if signed_in || row.status == Some(Status::AuthenticationRequired) {
                items.push(button(
                    "Clear authentication",
                    Intent::Confirm(Action::ClearAuthentication, vec![t.clone()]),
                ));
            }
        }
        if let Some(reason) = &row.restriction {
            items.push(info("Settings", reason.clone()));
        } else {
            for (name, action, value) in [
                ("Enable in this project", Action::EnableProject, Some(true)),
                (
                    "Disable in this project",
                    Action::DisableProject,
                    Some(false),
                ),
                ("Inherit settings in this project", Action::Inherit, None),
            ] {
                if row.project_enabled != value {
                    items.push(button(name, Intent::Run(action, vec![t.clone()])))
                }
            }
            if row.source != "Project" && (row.user_enabled.is_some() || t.plugin_id.is_some()) {
                let (name, action) = if row.user_enabled.unwrap_or(row.enabled) {
                    ("Disable for all projects", Action::DisableUser)
                } else {
                    ("Enable for all projects", Action::EnableUser)
                };
                items.push(button(name, Intent::Confirm(action, vec![t.clone()])));
            }
        }
        let auth = match auth {
            Some(McpAuthStatus::OAuth) => "OAuth",
            Some(McpAuthStatus::BearerToken) => "Bearer token",
            Some(McpAuthStatus::NotLoggedIn) => "Signed out",
            Some(McpAuthStatus::Unsupported) => "OAuth unavailable",
            _ => "Authentication unknown",
        };
        let mut params = panel(
            &label(t),
            format!(
                "{}   {auth}   Project: {}   User: {}",
                state(row),
                policy(row.project_enabled),
                policy(row.user_enabled)
            ),
            items,
        );
        params.view_id = Some(DETAIL);
        params.footer_note = self.notice.clone().map(Into::into);
        params
    }

    pub(super) fn confirm(&self, action: Action, targets: Vec<Target>) -> Panel {
        let enterprise = self
            .rows
            .iter()
            .any(|r| r.enterprise && targets.contains(&r.target));
        let title = match action {
            Action::ClearAuthentication if enterprise => {
                "Clear shared authentication for all enterprise MCP servers?"
            }
            Action::ClearAuthentication => {
                "Clear saved authentication for this server across chats?"
            }
            Action::ReconnectLoaded => "Reconnect in all matching loaded chats?",
            Action::Reconnect => "Retry these servers in this chat?",
            Action::EnableUser => "Enable for all projects that inherit this setting?",
            Action::DisableUser => "Disable for all projects that inherit this setting?",
            Action::EnableProject => "Enable these servers for this project?",
            _ => "Disable these servers for this project?",
        };
        let names = targets.iter().map(label).collect::<Vec<_>>().join(", ");
        let mut confirm = button("Confirm", Intent::Run(action, targets));
        confirm.dismiss_on_select = true;
        confirm.require_explicit_confirmation = true;
        Panel {
            title: Some(title.into()),
            subtitle: Some(names),
            require_full_confirmation: true,
            items: vec![
                Item {
                    name: "Cancel".into(),
                    dismiss_on_select: true,
                    ..Default::default()
                },
                confirm,
            ],
            ..Panel::picker()
        }
    }

    pub(super) fn browse(&self, t: &Target, page: Page) -> Panel {
        let mut items = vec![];
        let status = self.status(t);
        match page {
            Page::Tools => {
                if let Some(status) = status {
                    for (name, tool) in &status.tools {
                        let mut item = info(name, tool.description.clone().unwrap_or_default());
                        let data = serde_json::to_value(tool).expect("MCP tools serialize to JSON");
                        item.selected_note = Some(format!(
                            "Parameters: {}\nAnnotations: {}",
                            data["inputSchema"], data["annotations"]
                        ));
                        items.push(item);
                    }
                }
            }
            Page::Resources => {
                if let Some(status) = status {
                    for resource in &status.resources {
                        items.push(info(
                            &resource.name,
                            resource.description.clone().unwrap_or_default(),
                        ));
                    }
                    for template in &status.resource_templates {
                        items.push(info(&template.name, "Resource template"));
                    }
                }
            }
            Page::Commands => {
                for command in self.commands.iter().filter(|c| c.server == t.name) {
                    let kind = if command.skill_uri.is_some() {
                        "Skill"
                    } else {
                        "Prompt"
                    };
                    items.push(info(
                        &command.name,
                        format!(
                            "{kind}   {}",
                            command.description.as_deref().unwrap_or_default()
                        ),
                    ));
                }
            }
            Page::Diagnostics => {
                if let Some(row) = self.rows.iter().find(|r| &r.target == t) {
                    items.push(info("Source", &row.source));
                    if let Some(path) = &row.location {
                        items.push(info("Configuration", path));
                    }
                    if let Some(id) = &t.plugin_id {
                        items.push(info("Plugin", id));
                    }
                    if let Some(reason) = &row.restriction {
                        items.push(info("Policy", reason));
                    }
                    if row.project_enabled.is_some() && row.project_enabled != row.user_enabled {
                        items.push(info(
                            "Override",
                            "Project preferences take priority over user preferences.",
                        ));
                    }
                    items.push(info("Connection", state(row)));
                }
                if let Some(status) = status {
                    if let Some(origin) = &status.http_origin {
                        items.push(info("Origin", origin));
                    }
                    if status.tools_error.is_some() {
                        items.push(info(
                            "Tool discovery",
                            "Failed to list tools. Check the server and reconnect.",
                        ));
                    }
                }
            }
        }
        if items.is_empty() {
            items.push(info(
                "No entries",
                "Refresh status after the server connects.",
            ));
        }
        if !matches!(page, Page::Diagnostics) {
            items.sort_by(|a, b| a.name.cmp(&b.name));
        }
        panel(&label(t), format!("{page:?}"), items)
    }
}

impl ChatWidget {
    pub(super) fn redraw_mcp_menu(&mut self) {
        let Some(thread) = self.thread_id() else {
            return;
        };
        let menu = &self.fork.mcp_menu;
        let mut root = menu.panel();
        root.initial_tab_id = self.bottom_pane.present_tab(ROOT).map(str::to_owned);
        root.initial_selected_idx = self.bottom_pane.selected_index_for_present_view(ROOT);
        self.bottom_pane
            .replace_selection_view_if_present(ROOT, root);
        if menu.selected.is_some() {
            let mut detail = menu.detail(thread);
            detail.initial_selected_idx = self.bottom_pane.selected_index_for_present_view(DETAIL);
            self.bottom_pane
                .replace_selection_view_if_present(DETAIL, detail);
        }
    }
}
