//! [ag] Keep each parent panel open while inspecting a server.
use super::*;
use crate::bottom_pane::PickerSurface;
use crate::bottom_pane::SearchMode;
use crate::bottom_pane::SelectionItem as Item;
use crate::bottom_pane::SelectionTab;
use crate::bottom_pane::SelectionViewParams as Panel;
use crate::bottom_pane::picker_style::ForkPickerStyles;
use crate::style::StatusTone;
use crate::style::status_style;
use crate::style::user_message_style;
use codex_app_server_protocol::McpAuthStatus;
use crossterm::event::KeyCode;
use ratatui::style::Style;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Wrap;

fn button(name: impl Into<String>, intent: Intent) -> Item {
    let name = name.into();
    Item {
        search_value: Some(name.clone()),
        name,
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

fn styles() -> ForkPickerStyles {
    ForkPickerStyles::new(user_message_style().bg, /*focus*/ None)
}

fn menu_panel() -> Panel {
    Panel {
        fork_style: true,
        picker_surface: PickerSurface::Panel,
        max_visible_rows: 16,
        is_searchable: true,
        search_mode: SearchMode::OnDemand(crate::key_hint::plain(KeyCode::Char('/'))),
        footer_hint: Some(Line::from(vec![
            "enter".bold(),
            " select · ".into(),
            "/".bold(),
            " search · ".into(),
            "esc".bold(),
            " back".into(),
        ])),
        ..Default::default()
    }
}

fn panel(title: &str, subtitle: Line<'static>, mut items: Vec<Item>) -> Panel {
    items.push(Item::back());
    Panel {
        header: Box::new(
            Paragraph::new(vec![Line::from(title.to_owned().bold()), subtitle])
                .wrap(Wrap { trim: false }),
        ),
        items,
        ..menu_panel()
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

fn state_style(row: &Server) -> Style {
    if !row.enabled {
        return styles().secondary;
    }
    match row.status {
        Some(Status::Connected) => status_style(StatusTone::Success),
        Some(Status::Failed) => status_style(StatusTone::Failure),
        Some(Status::AuthenticationRequired | Status::Cancelled | Status::Starting) => {
            status_style(StatusTone::Attention)
        }
        _ => styles().secondary,
    }
}

pub(super) fn failure(summary: String, errors: Vec<String>, retry: Intent) -> Panel {
    let hint = match retry {
        Intent::RefreshStatus => "Refresh status without repeating the previous action.",
        Intent::Reload(false) => "Reload the MCP configuration for all loaded chats.",
        Intent::Run(Action::Reconnect, _) => "Retry the connection in this chat.",
        _ => "Retry the failed changes.",
    };
    let mut again = button("Try Again", retry);
    again.description = Some(hint.into());
    again.dismiss_on_select = true;
    let mut lines = vec![Line::styled(
        "MCP needs attention",
        status_style(StatusTone::Failure),
    )];
    if !summary.is_empty() {
        lines.push(Line::styled(summary, styles().secondary));
    }
    lines.extend(errors.into_iter().map(Line::from));
    Panel {
        header: Box::new(Paragraph::new(lines).wrap(Wrap { trim: false })),
        items: vec![again, Item::back()],
        allow_input_when_disconnected: true,
        footer_hint: Some(Line::from(vec![
            "enter".bold(),
            " select · ".into(),
            "esc".bold(),
            " back".into(),
        ])),
        fork_style: true,
        ..Panel::picker()
    }
}

pub(super) fn label(t: &Target) -> String {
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
    fn visible(&self, tab: &str) -> impl Iterator<Item = &Server> {
        self.rows.iter().filter(move |row| match tab {
            "Connected" => row.status == Some(Status::Connected) && row.enabled,
            "Needs attention" => needs_attention(row.status) || row.restriction.is_some(),
            "Disabled" => !row.enabled,
            _ => true,
        })
    }

    fn rows_for(&self, tab: &str) -> Vec<Item> {
        let mut items = vec![];
        for row in self.visible(tab) {
            let t = &row.target;
            let count = self
                .status(t)
                .filter(|_| row.enabled)
                .map(|s| format!("   {} tools", s.tools.len()))
                .unwrap_or_default();
            let mut item = button(label(t), Intent::Open(t.clone()));
            item.name_prefix_spans
                .push(Span::styled("● ", state_style(row)));
            item.category_tag = Some(state(row).into());
            item.description = Some(format!("{}{count}", row.source));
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
        let mut params = Panel {
            view_id: Some(ROOT),
            ..menu_panel()
        };
        params.search_items = self.rows_for("All");
        params.footer_hint = Some(Line::from(vec![
            "←/→".bold(),
            " switch · ".into(),
            "enter".bold(),
            " manage · ".into(),
            "/".bold(),
            " search · ".into(),
            "esc".bold(),
            " close".into(),
        ]));
        for title in ["All", "Connected", "Needs attention", "Disabled", "Actions"] {
            let mut items = self.rows_for(title);
            if title == "Actions" {
                items = vec![
                    button("Refresh status", Intent::RefreshStatus),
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
                items.push(button("Refresh status", Intent::RefreshStatus))
            }
            params.tabs.push(SelectionTab {
                id: title.into(),
                label: title.into(),
                header: Box::new(
                    Paragraph::new(Line::from(vec![
                        "MCP servers   ".bold(),
                        self.notice_line().unwrap_or_else(|| {
                            Span::styled(
                                format!("{} configured", self.rows.len()),
                                styles().secondary,
                            )
                        }),
                    ]))
                    .wrap(Wrap { trim: false }),
                ),
                items,
            });
        }
        params
    }

    fn notice_line(&self) -> Option<Span<'static>> {
        self.confirmation
            .as_ref()
            .map(|text| Span::styled(format!("✓ {text}"), styles().label))
            .or_else(|| {
                self.notice
                    .as_ref()
                    .map(|text| Span::styled(text.clone(), styles().secondary))
            })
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
        let mut inspection = vec![];
        for (title, page) in [
            ("View tools", Page::Tools),
            ("View prompts and skills", Page::Commands),
            ("View resources", Page::Resources),
            ("Configuration and diagnostics", Page::Diagnostics),
        ] {
            if row.enabled || matches!(page, Page::Diagnostics) {
                inspection.push(button(title, Intent::Browse(t.clone(), page)));
            }
        }
        let mut connection = vec![];
        if row.enabled && !row.enterprise {
            connection.push(button(
                "Reconnect in this chat",
                Intent::Run(Action::Reconnect, vec![t.clone()]),
            ));
            connection.push(button(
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
            connection.push(Item {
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
                connection.push(button(
                    "Clear authentication",
                    Intent::Confirm(Action::ClearAuthentication, vec![t.clone()]),
                ));
            }
        }
        let mut settings = vec![];
        if let Some(reason) = &row.restriction {
            settings.push(info("Settings", reason.clone()));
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
                    settings.push(button(name, Intent::Run(action, vec![t.clone()])))
                }
            }
            if row.source != "Project" && (row.user_enabled.is_some() || t.plugin_id.is_some()) {
                let (name, action) = if row.user_enabled.unwrap_or(row.enabled) {
                    ("Disable for all projects", Action::DisableUser)
                } else {
                    ("Enable for all projects", Action::EnableUser)
                };
                settings.push(button(name, Intent::Confirm(action, vec![t.clone()])));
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
            Line::from(vec![
                Span::styled("● ", state_style(row)),
                Span::styled(state(row), styles().label.bold()),
                Span::styled(format!("   {auth}"), styles().secondary),
                Span::styled("   Project  ", styles().heading()),
                Span::styled(policy(row.project_enabled), styles().value),
                Span::styled("   User  ", styles().heading()),
                Span::styled(policy(row.user_enabled), styles().value),
            ]),
            Item::grouped([inspection, connection, settings]),
        );
        params.header_gap = 0;
        params.view_id = Some(DETAIL);
        params.footer_note = self.notice_line().map(Line::from);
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
            fork_style: true,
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
        let heading = match page {
            Page::Tools => "Tools",
            Page::Commands => "Prompts and skills",
            Page::Resources => "Resources",
            Page::Diagnostics => "Configuration and diagnostics",
        };
        panel(&label(t), Line::styled(heading, styles().heading()), items)
    }
}

#[derive(Default)]
pub(super) struct Focus {
    target: Option<Target>,
    tab_action: Option<String>,
    detail: Option<String>,
}

fn action_key(name: &str) -> &str {
    match name {
        "Disable for all projects" => "Enable for all projects",
        "Disable in this project" => "Enable in this project",
        "Re-authenticate" => "Authenticate",
        _ => name,
    }
}

impl ChatWidget {
    pub(super) fn mcp_focus(&self, thread: ThreadId) -> Focus {
        let menu = &self.fork.mcp_menu;
        let mut focus = Focus::default();
        if let Some((Some(index), search)) = self.bottom_pane.selection_state_for_present_view(ROOT)
        {
            let tab = if search {
                "All"
            } else {
                self.bottom_pane.present_tab(ROOT).unwrap_or("All")
            };
            if tab == "Actions" {
                focus.tab_action = menu
                    .panel()
                    .tabs
                    .into_iter()
                    .find(|t| t.id == tab)
                    .and_then(|t| t.items.get(index).map(|item| item.name.clone()));
            } else {
                focus.target = menu.visible(tab).nth(index).map(|row| row.target.clone());
            }
        }
        if let Some(index) = self.bottom_pane.selected_index_for_present_view(DETAIL) {
            focus.detail = menu
                .detail(thread)
                .items
                .get(index)
                .map(|item| item.name.clone());
        }
        focus
    }

    pub(super) fn redraw_mcp_menu(&mut self, focus: Focus) {
        let Some(thread) = self.thread_id() else {
            return;
        };
        let Some((index, search)) = self.bottom_pane.selection_state_for_present_view(ROOT) else {
            return;
        };
        let menu = &self.fork.mcp_menu;
        let mut root = menu.panel();
        root.initial_tab_id = self.bottom_pane.present_tab(ROOT).map(str::to_owned);
        let tab = if search {
            "All"
        } else {
            root.initial_tab_id.as_deref().unwrap_or("All")
        };
        root.initial_selected_idx = if let Some(target) = focus.target {
            menu.visible(tab)
                .position(|row| row.target == target)
                .or(index)
        } else if let Some(name) = focus.tab_action {
            root.tabs
                .iter()
                .find(|t| t.id == tab)
                .and_then(|t| t.items.iter().position(|item| item.name == name))
        } else {
            index
        };
        self.bottom_pane
            .replace_selection_view_if_present(ROOT, root);
        if menu.selected.is_some() {
            let mut detail = menu.detail(thread);
            if let Some(name) = focus.detail {
                detail.initial_selected_idx = detail
                    .items
                    .iter()
                    .position(|item| item.name == name)
                    .or_else(|| {
                        detail
                            .items
                            .iter()
                            .position(|item| action_key(&item.name) == action_key(&name))
                    })
                    .or_else(|| detail.items.iter().position(|item| item.cancel_on_select));
            }
            self.bottom_pane
                .replace_selection_view_if_present(DETAIL, detail);
        }
    }
}
