//! [ag] Remember the last Delegation selection while the chat uses Default or Plan.

use super::*;
use crate::bottom_pane::MultiSelectItem;
use crate::bottom_pane::MultiSelectPicker;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use crate::bottom_pane::delegation_columns;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::Team;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::Action;
use codex_settings::subagent::event;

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
                    "Invalid saved Delegation setting. Select a level with /coordination.".into(),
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

    pub(in crate::chatwidget) fn open_coordination_picker(&mut self) {
        self.open_coordination_levels(false);
    }

    pub(crate) fn open_coordination_levels(&mut self, global: bool) {
        self.show_levels(if global {
            Destination::Global
        } else {
            Destination::Chat
        });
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
        let in_turn = "Changes can take effect during the current turn. Tools already running finish normally.";
        let global_scope =
            "This setting applies to all teams unless a chat has its own coordination level.";
        let (title, note, current, back) = match &destination {
            Destination::Global => (
                "Default Coordination Level",
                format!("{global_scope} {in_turn}"),
                Some(default),
                Some(Action::Root(3)),
            ),
            Destination::Chat => (
                "Coordination Level for This Chat",
                format!("This setting applies only to the current chat. {in_turn}"),
                self.coordination_choice().coordination(),
                None,
            ),
            Destination::Plan(thread, team, selected) => (
                "Choose a Coordination Level",
                "Codex will ask which tools the coordinator can use before implementation begins."
                    .to_owned(),
                *selected,
                Some(Action::ReturnToPlan(*thread, team.clone(), *selected)),
            ),
            Destination::Setup(team, _) => (
                "Default Coordination Level",
                format!("{global_scope} {in_turn}"),
                Some(default),
                Some(Action::SetupDone(team.clone())),
            ),
        };
        let setup = matches!(destination, Destination::Setup(..));
        let mut items = CoordinationLevel::ALL
            .into_iter()
            .map(|level| {
                let selected = current.filter(|access| access.level == level);
                let value = selected.unwrap_or_else(|| level.suggested());
                let action = match &destination {
                    Destination::Plan(id, team, _) => Action::PlanAccess(*id, team.clone(), value),
                    Destination::Setup(team, recommended) => {
                        Action::SetupAccess(team.clone(), *recommended, value)
                    }
                    Destination::Global => Action::Customize(true, value),
                    Destination::Chat => Action::Customize(false, value),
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
                    dismiss_on_select: setup,
                    dismiss_parent_on_child_accept: !setup,
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        if matches!(destination, Destination::Chat)
            && let Some(thread_id) = self.thread_id
            && let Some(mask) =
                collaboration_modes::mask_for_kind(&self.model_catalog, default.mode())
        {
            items.push(SelectionItem {
                name: format!("Use Global Default ({})", default.label()),
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::ClearCoordination {
                        thread_id,
                        mask: mask.clone(),
                    })
                })],
                dismiss_on_select: true,
                ..Default::default()
            });
        }
        let (subtitle, initial_selected_idx) = if let Destination::Setup(team, recommended) =
            &destination
        {
            let subtitle = format!(
                "Codex recommends {} for {}. The current global setting is {}.",
                recommended.label(),
                team.name,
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
                "The coordination level determines how much work the coordinator performs and how much it assigns to subagents.".into(),
                items.iter().position(|item| item.is_current),
            )
        };
        items.push(SelectionItem::back());
        let params = SelectionViewParams {
            title: Some(title.into()),
            subtitle: Some(subtitle),
            footer_note: Some(Line::from(note)),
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
            if global {
                Destination::Global
            } else {
                Destination::Chat
            },
            access,
        );
    }

    pub(crate) fn open_plan_access_checkboxes(
        &mut self,
        thread_id: ThreadId,
        team: Option<Team>,
        access: Access,
    ) {
        self.show_access(Destination::Plan(thread_id, team, None), access);
    }

    pub(crate) fn open_setup_access_checkboxes(
        &mut self,
        team: Team,
        recommended: CoordinationLevel,
        access: Access,
    ) {
        self.show_access(Destination::Setup(team, recommended), access);
    }

    fn show_access(&mut self, destination: Destination, access: Access) {
        let mut items = [
            (
                "files",
                "Inspect Files",
                "Read files and search the workspace.",
                access.inspect,
            ),
            (
                "web",
                "Search the Web",
                "Look up information online.",
                access.web,
            ),
            (
                "commands",
                "Run Commands and Edit Files",
                "Execute commands and modify files.",
                access.commands,
            ),
        ]
        .into_iter()
        .map(|(id, name, description, enabled)| MultiSelectItem {
            id: id.into(),
            name: name.into(),
            description: Some(description.into()),
            enabled,
            ..Default::default()
        })
        .collect::<Vec<_>>();
        items.push(MultiSelectItem {
            name: "Back".into(),
            cancel_on_select: true,
            ..Default::default()
        });
        let thread = self.thread_id;
        let catalog = self.model_catalog.clone();
        let back = match &destination {
            Destination::Setup(team, recommended) => {
                Some(Action::SetupLevels(team.clone(), *recommended))
            }
            _ => None,
        };
        let timing = match destination {
            Destination::Plan(..) => {
                "Select Implement Plan to apply these permissions and start work."
            }
            Destination::Global | Destination::Chat => {
                "Changes apply to subsequent tool calls, including during the current turn."
            }
            Destination::Setup(..) => {
                "These defaults apply to subsequent tool calls in chats without an override."
            }
        };
        let note = format!("Workspace restrictions and approval settings still apply. {timing}");
        let picker = MultiSelectPicker::builder(
            access.level.label().into(),
            Some(
                "These permissions control which tools the coordinator can use directly. Each subagent keeps its own permissions."
                    .into(),
            ),
            self.app_event_tx.clone(),
        )
        .list_keymap(self.bottom_pane.list_keymap())
        .items(items)
        .on_confirm(move |ids, tx| {
            let access = Access {
                level: access.level,
                inspect: ids.iter().any(|id| id == "files"),
                web: ids.iter().any(|id| id == "web"),
                commands: ids.iter().any(|id| id == "commands"),
            };
            let action = match &destination {
                Destination::Plan(id, team, _) => Action::PlanMenu(
                    *id,
                    team.clone(),
                    Some(access),
                ),
                Destination::Global => Action::SetAccess(access),
                Destination::Setup(team, recommended) => {
                    Action::SaveSetupAccess(team.clone(), *recommended, access)
                }
                Destination::Chat => {
                    if let Some(thread_id) = thread
                        && let Some(mask) = collaboration_modes::mask_for_kind(&catalog, access.mode())
                    {
                        tx.send(AppEvent::SelectCoordination { thread_id, mask });
                    }
                    return;
                }
            };
            tx.send(AppEvent::ForkSetting(event(action)));
        })
        .on_cancel(move |tx| {
            if let Some(action) = &back {
                tx.send(AppEvent::ForkSetting(event(action.clone())));
            }
        })
        .build()
        .with_item_name_width("Run Commands and Edit Files".len())
        .with_wrapped_rows()
        .with_footer_note(Line::from(note));
        self.bottom_pane.show_view(Box::new(picker));
    }
}
