//! [ag] Remember the last Delegation selection while the chat uses Default or Plan.

use super::*;
use crate::bottom_pane::MultiSelectItem;
use crate::bottom_pane::MultiSelectPicker;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;
use codex_config::config_toml::delegation::Access;
use codex_config::config_toml::delegation::Selection;
use codex_protocol::delegation::CoordinationLevel;

impl ChatWidget {
    pub(crate) fn coordination_choice(&self) -> ModeKind {
        self.fork
            .coordination
            .unwrap_or_else(|| self.local_settings.delegation.access.mode())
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
                    self.add_error_message(format!("Cannot read the saved pair. {error}"))
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => self.add_error_message(format!("Cannot read the saved pair. {error}")),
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
        self.fork.delegation_pair = pair;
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
        let default = self.local_settings.delegation.access;
        let current = if global {
            default
        } else {
            self.coordination_choice().coordination().unwrap_or(default)
        };
        let mut items = CoordinationLevel::ALL
            .into_iter()
            .map(|level| {
                let active = level == current.level;
                let value = if active { current } else { level.suggested() };
                SelectionItem {
                    name: value.label(),
                    description: Some(level.instructions().to_owned()),
                    is_current: active,
                    actions: vec![Box::new(move |tx| {
                        tx.send(AppEvent::ForkSetting(codex_settings::subagent::event(
                            codex_settings::subagent::Action::Customize(global, value),
                        )));
                    })],
                    dismiss_on_select: true,
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        if !global
            && let Some(thread_id) = self.thread_id
            && let Some(mask) =
                collaboration_modes::mask_for_kind(&self.model_catalog, default.mode())
        {
            items.push(SelectionItem {
                name: format!("Use global default ({})", default.label()),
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
        self.bottom_pane.show_selection_view(SelectionViewParams {
            title: Some(if global {
                "Default coordination level".into()
            } else {
                "Coordination level for this chat".into()
            }),
            initial_selected_idx: items.iter().position(|item| item.is_current),
            items,
            ..SelectionViewParams::picker()
        });
    }

    pub(crate) fn open_access_checkboxes(&mut self, global: bool, access: Access) {
        let items = [
            (
                "files",
                "Inspect files",
                "Read files, list directories and search text.",
                access.inspect,
            ),
            (
                "web",
                "Search the web",
                "Search when the provider supports it.",
                access.web,
            ),
            (
                "commands",
                "Run commands and edit files",
                "Commands can also read files. Workspace restrictions still apply.",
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
        .collect();
        let thread = self.thread_id;
        let catalog = self.model_catalog.clone();
        let picker = MultiSelectPicker::builder(
            access.level.label().into(),
            Some(access.level.instructions().into()),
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
            if global {
                tx.send(AppEvent::ForkSetting(codex_settings::subagent::event(
                    codex_settings::subagent::Action::SetAccess(access),
                )));
            } else if let Some(thread_id) = thread
                && let Some(mask) = collaboration_modes::mask_for_kind(&catalog, access.mode())
            {
                tx.send(AppEvent::SelectCoordination { thread_id, mask });
            }
        })
        .build()
        .with_item_name_width("Run commands and edit files".len());
        self.bottom_pane.show_view(Box::new(picker));
    }
}
