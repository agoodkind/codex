//! [ag] Remember the last Delegation selection while the chat uses Default or Plan.

use super::*;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionToggle;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::delegation_columns;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Team;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::Action;
use codex_settings::subagent::event;
use codex_settings::subagent::panel::Permissions;
use codex_settings::subagent::panel::Tools;

#[derive(Clone)]
enum Destination {
    Global,
    Chat,
    Plan(ThreadId, Option<Team>, Option<Access>),
    Setup(Team, CoordinationLevel),
}

impl ChatWidget {
    pub(crate) fn coordination_choice(&self) -> ModeKind {
        self.fork
            .coordination
            .unwrap_or_else(|| self.local_settings.delegation.access.mode())
    }

    pub(crate) fn reopen_plan_implementation(&mut self) {
        let mut view = plan_implementation::selection_view_params(
            collaboration_modes::default_mode_mask(&self.model_catalog),
            self.transcript.latest_proposed_plan_markdown.as_deref(),
            self.plan_implementation_context_usage_label().as_deref(),
        );
        view.initial_selected_idx = Some(1);
        self.bottom_pane.show_selection_view(view);
    }

    pub(crate) fn implement_with_subagents(&mut self) {
        let message = plan_implementation::PLAN_IMPLEMENTATION_CODING_MESSAGE
            .to_owned()
            .into();
        if self.is_plan_streaming_in_tui() {
            self.queue_user_message(message);
        } else {
            self.submit_user_message(message);
        }
    }

    const DELEGATION_ENTRY: &str = "delegation-entry";

    pub(in crate::chatwidget) fn check_resumed_team(&mut self) {
        self.fork.missing_team_on_resume = self.active_mode_kind().pair_key().filter(|key| {
            self.thread_params_mode == crate::ThreadParamsMode::Embedded
                && self.local_settings.delegation.team_by_key(*key).is_none()
        });
    }

    fn needs_replacement_team(&self) -> bool {
        self.fork.missing_team_on_resume.is_some_and(|key| {
            self.active_mode_kind().pair_key() == Some(key)
                && self.local_settings.delegation.team_by_key(key).is_none()
        })
    }

    pub(in crate::chatwidget) fn request_replacement_team(&self) -> bool {
        if !self.needs_replacement_team() || self.is_user_turn_pending_or_running() {
            return false;
        }
        self.request_pair_action(Action::List(Some(self.active_mode_kind())));
        true
    }

    pub(crate) fn prepare_delegation_entry(&self, view: &mut codex_settings::Menu) {
        let guidance = if self.needs_replacement_team() {
            "This chat’s team is no longer available. Choose a team or press Shift+Tab to return to Default. Codex will keep the draft."
        } else if self.active_mode_kind().is_delegation() {
            return;
        } else {
            "Delegation needs a team. Choose or create one, or press Shift+Tab to return to Default."
        };
        view.view_id = Self::DELEGATION_ENTRY;
        view.subtitle = Some(guidance.into());
        if !self.local_settings.delegation.normalized().teams.is_empty() {
            view.note =
                Some("Choosing a team switches this chat to Delegation immediately.".into());
        }
    }

    pub(crate) fn show_team_list(&mut self, menu: codex_settings::Menu) {
        let mut picker = crate::config_panel::fork::delegation_view(menu);
        if picker.view_id == Some(Self::DELEGATION_ENTRY) {
            let mut hints = crate::bottom_pane::popup_consts::picker_hint_line_for_keymap(
                &self.bottom_pane.list_keymap(),
            );
            if !hints.spans.is_empty() {
                hints.push_span(" · ".dim());
            }
            hints.push_span("shift+tab".bold());
            hints.push_span(" to Default".dim());
            picker.footer_hint = Some(hints);
        }
        self.show_selection_view(picker);
    }

    pub(in crate::chatwidget) fn skip_delegation_picker(&mut self, key: KeyEvent) -> bool {
        if key.kind != KeyEventKind::Press
            || !key_hint::plain(KeyCode::BackTab).is_press(key)
            || self.bottom_pane.active_view_id() != Some(Self::DELEGATION_ENTRY)
            || self.blocks_direct_input
            || !self.collaboration_modes_enabled()
        {
            return false;
        }
        let Some(mask) = collaboration_modes::default_mode_mask(&self.model_catalog) else {
            return false;
        };
        self.bottom_pane
            .dismiss_active_view_if_id(Self::DELEGATION_ENTRY);
        self.set_collaboration_mask_from_user_action(mask);
        if self.bottom_pane.no_modal_or_popup_active() {
            self.on_modal_or_popup_closed();
        }
        true
    }

    pub(crate) fn request_pair_action(&self, action: codex_settings::subagent::Action) {
        self.app_event_tx
            .send(AppEvent::ForkSetting(codex_settings::subagent::event(
                action,
            )));
    }

    pub(crate) fn refresh_delegation_access(&mut self) {
        if self.fork.coordination.is_none()
            && self.active_mode_kind().is_delegation()
            && let Some(mask) =
                collaboration_modes::mask_for_kind(&self.model_catalog, self.coordination_choice())
        {
            self.set_collaboration_mask_direct(mask);
        }
    }

    fn coordination_path(&self) -> Option<std::path::PathBuf> {
        if self.config.ephemeral {
            return None;
        }
        let thread = self.thread_id?;
        Some(
            self.local_settings
                .codex_home
                .as_path()
                .join("coordination")
                .join(format!("{:?}", self.thread_params_mode))
                .join(format!("{thread}.json")),
        )
    }

    pub(in crate::chatwidget) fn restore_coordination(&mut self) {
        if self.config.ephemeral {
            return;
        }
        self.fork.coordination = None;
        self.fork.delegation_pair = None;
        let Some(path) = self.coordination_path() else {
            return;
        };
        match std::fs::read(path.with_extension("pair.json")) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(saved) => self.fork.delegation_pair = saved,
                Err(error) => {
                    self.add_error_message(format!("Cannot read the saved team. {error}"))
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.add_error_message(format!("Cannot read the saved team. {error}")),
        }
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<ModeKind>(&bytes) {
                Ok(ModeKind::Default) => {}
                Ok(mode) if mode.is_delegation() => self.fork.coordination = Some(mode),
                _ => self.add_error_message(
                    "Invalid saved Delegation setting. Select a level with /delegation.".into(),
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                self.add_error_message(format!("Cannot read the Delegation setting: {error}"))
            }
        }
    }

    pub(crate) fn remember_coordination(&mut self, mode: ModeKind) {
        if self.fork.coordination == Some(mode) {
            return;
        }
        let mode = match mode.coordination() {
            Some(access) => access.mode(),
            None => mode,
        };
        self.fork.coordination = mode.is_delegation().then_some(mode);
        let Some(path) = self.coordination_path() else {
            return;
        };
        self.save_coordination_state(path, &mode);
    }

    pub(crate) fn remember_pair(&mut self, pair: Option<Selection>) {
        self.fork.missing_team_on_resume = None;
        self.fork.delegation_pair = pair.map(Box::new);
        self.update_collaboration_mode_indicator();
        if let Some(path) = self.coordination_path() {
            let pair = self.fork.delegation_pair.clone();
            self.save_coordination_state(path.with_extension("pair.json"), &pair);
        }
    }

    fn save_coordination_state(&mut self, path: std::path::PathBuf, value: &impl serde::Serialize) {
        let save = || -> std::io::Result<()> {
            let directory = path.parent().expect("coordination directory");
            std::fs::create_dir_all(directory)?;
            let file = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&file, value)?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(error) = save() {
            self.add_error_message(format!("Cannot save the Delegation setting: {error}"));
        }
    }

    pub(crate) fn open_coordination_levels(&mut self, global: bool) {
        self.show_levels(if global {
            Destination::Global
        } else {
            Destination::Chat
        });
    }

    pub(crate) fn inherits_delegation(&self) -> bool {
        self.fork.coordination.is_none()
    }

    pub(crate) fn open_plan_coordination(
        &mut self,
        thread_id: ThreadId,
        team: Option<Team>,
        selected: Option<Access>,
    ) {
        self.show_levels(Destination::Plan(thread_id, team, selected));
    }

    pub(crate) fn open_setup_coordination(&mut self, team: Team, recommended: CoordinationLevel) {
        self.show_levels(Destination::Setup(team, recommended));
    }

    fn show_levels(&mut self, destination: Destination) {
        let default = self.local_settings.delegation.access;
        let in_turn = "Running tools finish normally.";
        let global_scope = "Changes apply to new tool calls unless a chat has its own settings.";
        let (title, note, current, back) = match &destination {
            Destination::Global => (
                "Default Delegation Level",
                format!("{global_scope} {in_turn}"),
                Some(default),
                Some(Action::Root(3)),
            ),
            Destination::Chat => (
                "Delegation Level",
                if self.active_mode_kind().is_delegation() {
                    format!("This setting applies only to this chat. {in_turn}")
                } else {
                    "This setting applies when this chat enters Delegation.".to_owned()
                },
                self.fork
                    .delegation_panel
                    .as_ref()
                    .map(|panel| panel.access),
                Some(Action::ReturnToPanel(1)),
            ),
            Destination::Plan(thread, team, selected) => (
                "Choose a Delegation Level",
                "Review Allowed Tools before selecting Implement Plan.".to_owned(),
                *selected,
                Some(Action::ReturnToPlan(*thread, team.clone(), *selected)),
            ),
            Destination::Setup(team, _) => (
                "Default Delegation Level",
                format!("{global_scope} {in_turn}"),
                Some(default),
                Some(Action::SetupDone(team.clone())),
            ),
        };

        let mut items = CoordinationLevel::ALL
            .into_iter()
            .map(|level| {
                let selected = current.filter(|access| access.level == level);
                let value = selected.unwrap_or_else(|| level.suggested());
                let action = match &destination {
                    Destination::Plan(id, team, _) => {
                        Action::PlanMenu(*id, team.clone(), Some(value))
                    }
                    Destination::Setup(team, recommended) => {
                        Action::SetupAccess(team.clone(), *recommended, value)
                    }
                    Destination::Global => Action::Customize(true, value),
                    Destination::Chat => Action::PickPanelLevel(level),
                };
                let (role, description) = match level {
                    CoordinationLevel::Delegate => ("Manage", "Assigns all work to subagents."),
                    CoordinationLevel::Review => {
                        ("Review", "Checks results and requests corrections.")
                    }
                    CoordinationLevel::Help => ("Assist", "Handles smaller tasks directly."),
                    CoordinationLevel::Share => {
                        ("Implement", "Shares implementation with subagents.")
                    }
                };
                SelectionItem {
                    name: value.label(),
                    category_tag: Some(role.into()),
                    description: Some(description.into()),
                    is_current: selected.is_some(),
                    actions: vec![Box::new(move |tx| {
                        tx.send(AppEvent::ForkSetting(event(action.clone())));
                    })],
                    dismiss_on_select: true,
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        if matches!(destination, Destination::Chat) {
            items.push(SelectionItem {
                name: format!("Use Global Default ({})", default.label()),
                actions: vec![Box::new(|tx| {
                    tx.send(AppEvent::ForkSetting(event(Action::PanelDefault)))
                })],
                dismiss_on_select: true,
                ..Default::default()
            });
        }
        let (subtitle, initial_selected_idx) =
            if let Destination::Setup(team, recommended) = &destination {
                let subtitle = format!(
                    "Codex recommends {} for {}. The current global setting is {}.",
                    recommended.label(),
                    codex_settings::subagent::team_label(team, &Default::default()),
                    default.label(),
                );
                let team = team.clone();
                items.push(SelectionItem {
                    name: "Keep Current Setting".into(),
                    dismiss_on_select: true,
                    actions: vec![Box::new(move |tx| {
                        tx.send(AppEvent::ForkSetting(event(Action::SetupDone(
                            team.clone(),
                        ))));
                    })],
                    ..Default::default()
                });
                (
                    subtitle,
                    CoordinationLevel::ALL
                        .iter()
                        .position(|level| level == recommended),
                )
            } else {
                (
                "Choose how much work the coordinator does and how much it assigns to subagents."
                    .into(),
                items.iter().position(|item| item.is_current),
            )
            };
        items.push(SelectionItem::back());
        let params = SelectionViewParams {
            title: Some(title.into()),
            subtitle: Some(format!("{subtitle} {note}")),
            on_cancel: Some(Box::new(move |tx| {
                if let Some(action) = &back {
                    tx.send(AppEvent::ForkSetting(event(action.clone())));
                }
            })),
            initial_selected_idx,
            items,
            ..SelectionViewParams::picker()
        };
        self.bottom_pane.show_selection_view(delegation_columns(
            params,
            Some(("Level", "Coordinator’s Role", "Description")),
        ));
    }

    pub(crate) fn open_access_checkboxes(&mut self, global: bool, access: Access) {
        self.show_access(
            if global { Tools::Global } else { Tools::Chat },
            access,
            None,
        );
    }

    pub(crate) fn open_plan_access_checkboxes(
        &mut self,
        thread_id: ThreadId,
        team: Option<Team>,
        access: Access,
    ) {
        self.show_access(Tools::Plan(thread_id, team), access, None);
    }

    pub(crate) fn open_setup_access_checkboxes(
        &mut self,
        team: Team,
        recommended: CoordinationLevel,
        access: Access,
    ) {
        self.show_access(Tools::Setup(team, recommended), access, None);
    }

    pub(crate) fn show_access(&mut self, scope: Tools, access: Access, error: Option<String>) {
        let active = self.active_mode_kind().is_delegation();
        let timing = match scope {
            Tools::Plan(..) => "These choices apply when implementation starts.",
            Tools::Chat if !active => "These choices apply when this chat enters Delegation.",
            Tools::Chat => {
                "Changes save automatically for this chat and apply to subsequent tool calls."
            }
            Tools::Global | Tools::Setup(..) => {
                "Changes save automatically for all teams unless a chat has its own settings."
            }
        };
        let mut items = [
            (
                "Inspect Files",
                "Read files and search the workspace.",
                access.inspect,
            ),
            ("Search the Web", "Look up information online.", access.web),
            (
                "Run Commands and Edit Files",
                "Execute commands and modify files.",
                access.commands,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (name, description, enabled))| SelectionItem {
            name: name.into(),
            description: Some(description.into()),
            checkbox_toggle: true,
            toggle: Some(SelectionToggle {
                is_on: enabled,
                action: Box::new(move |enabled, tx| {
                    tx.send(AppEvent::ForkSetting(event(Action::ToolsToggle(
                        index, enabled,
                    ))))
                }),
            }),
            dismiss_on_select: false,
            ..Default::default()
        })
        .collect::<Vec<_>>();
        items.push(SelectionItem::back());
        let params = SelectionViewParams {
            fork_style: true,
            view_id: Some("delegation-tools"),
            title: Some(format!("Allowed Tools · {}", access.level.label())),
            subtitle: Some(error.unwrap_or_else(|| format!(
                "Choose tools for the coordinator. Each subagent keeps its own permissions. {timing} Workspace restrictions and approval settings still apply."
            ))),
            footer_hint: Some(crate::bottom_pane::popup_consts::checkbox_picker_hint_line(
                &self.bottom_pane.list_keymap(),
            )),
            on_cancel: Some(Box::new(|tx| tx.send(AppEvent::ForkSetting(event(Action::ToolsBack))))),
            auto_number_shortcuts: false,
            items,
            ..SelectionViewParams::picker()
        };
        self.fork.delegation_tools = Some(Box::new(Permissions { scope, access }));
        self.bottom_pane.show_selection_view(params);
    }
}
