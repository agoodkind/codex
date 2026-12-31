//! [ag] Remember the last Delegation selection while the chat uses Default or Plan.

use super::*;
use crate::bottom_pane::SelectionItem;
use crate::bottom_pane::SelectionViewParams;

impl ChatWidget {
    pub(in crate::chatwidget) fn coordination_choice(&self) -> ModeKind {
        self.fork.coordination.unwrap_or(ModeKind::Delegation)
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
        self.fork.coordination = None;
        let Some(path) = self.coordination_path() else {
            return;
        };
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice::<ModeKind>(&bytes) {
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

    pub(in crate::chatwidget) fn remember_coordination(&mut self, mode: ModeKind) {
        if !mode.is_delegation() || self.fork.coordination == Some(mode) {
            return;
        }
        self.fork.coordination = Some(mode);
        let Some(path) = self.coordination_path() else {
            return;
        };
        let save = || -> std::io::Result<()> {
            let directory = path.parent().expect("coordination directory");
            std::fs::create_dir_all(directory)?;
            let file = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&file, &mode)?;
            file.persist(path)?;
            Ok(())
        };
        if let Err(error) = save() {
            self.add_error_message(format!("Cannot save the Delegation setting: {error}"));
        }
    }

    pub(in crate::chatwidget) fn open_coordination_picker(&mut self) {
        let Some(thread_id) = self.thread_id else {
            self.add_error_message(
                "Wait for the chat to start before choosing a Delegation setting.".into(),
            );
            return;
        };
        let mut items = Vec::new();
        for (mode, name, description) in [
            (
                ModeKind::Delegation,
                "Coordination only",
                "Manage subagents, track the plan, and ask questions.",
            ),
            (
                ModeKind::DelegationFiles,
                "File inspection",
                "Also read files, list directories, and search text.",
            ),
            (
                ModeKind::DelegationWeb,
                "Web research",
                "Also search the web when the provider supports it.",
            ),
        ] {
            let Some(mask) = collaboration_modes::mask_for_kind(&self.model_catalog, mode) else {
                continue;
            };
            items.push(SelectionItem {
                name: name.into(),
                description: Some(description.into()),
                is_current: self.coordination_choice() == mode,
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::SelectCoordination {
                        thread_id,
                        mask: mask.clone(),
                    });
                })],
                dismiss_on_select: true,
                ..Default::default()
            });
        }
        if items.is_empty() {
            self.add_error_message(
                "This server does not offer Delegation. Update the server to use /coordination."
                    .into(),
            );
            return;
        }
        self.bottom_pane.show_selection_view(SelectionViewParams {
            title: Some("Delegation mode".into()),
            initial_selected_idx: items.iter().position(|item| item.is_current),
            items,
            ..SelectionViewParams::picker()
        });
    }
}
