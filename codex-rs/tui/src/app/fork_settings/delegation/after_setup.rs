//! [ag] Offer a default coordination level and show the saved team after setup.

use super::*;
use codex_protocol::delegation::CoordinationLevel;

#[cfg(test)]
mod tests;

impl App {
    pub(super) fn after_team_setup(&mut self, team: Team, recommended: CoordinationLevel) {
        self.chat_widget.open_setup_coordination(team, recommended);
    }

    pub(super) async fn after_setup_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        let team = match &action {
            Action::SetupLevels(team, _)
            | Action::SetupAccess(team, _, _)
            | Action::SaveSetupAccess(team, _, _)
            | Action::SetupDone(team) => team,
            _ => unreachable!("team setup action"),
        };
        ensure!(
            self.local_settings
                .delegation
                .normalized()
                .teams
                .contains(team),
            "The saved team changed. Reopen Agent Teams."
        );
        let team = match action {
            Action::SetupLevels(team, recommended) => {
                self.after_team_setup(team, recommended);
                return Ok(());
            }
            Action::SetupAccess(team, recommended, access) => {
                self.chat_widget
                    .open_setup_access_checkboxes(team, recommended, access);
                return Ok(());
            }
            Action::SaveSetupAccess(team, recommended, access) => {
                if let Err(error) = self.save_delegation_access(server, access).await {
                    if self
                        .local_settings
                        .delegation
                        .normalized()
                        .teams
                        .contains(&team)
                    {
                        self.after_team_setup(team, recommended);
                    }
                    return Err(error);
                }
                self.chat_widget.refresh_delegation_access();
                team
            }
            Action::SetupDone(team) => team,
            _ => unreachable!("team setup action"),
        };

        let config = self.local_settings.delegation.normalized();
        let index = config
            .teams
            .iter()
            .position(|saved| saved == &team)
            .ok_or_else(|| eyre!("The saved team changed. Reopen Agent Teams."))?;
        let (labels, _) = self.delegation_labels(server, &config).await;
        let can_apply = self.chat_widget.thread_id().is_some()
            && self.active_thread_id() == self.chat_widget.thread_id();
        let menu = setup_done_menu(
            &config,
            team,
            index,
            &labels,
            self.chat_widget.coordination_choice(),
            can_apply,
        );
        self.chat_widget
            .show_selection_view(fork::delegation_view(menu));
        Ok(())
    }
}

fn setup_done_menu(
    config: &Delegation,
    team: Team,
    index: usize,
    labels: &ui::TeamLabels,
    mode: ModeKind,
    can_apply: bool,
) -> codex_settings::Menu {
    let is_default = config.default_team.as_ref() == Some(&team.id);
    let mut view_team = ui::item(
        "View Team",
        Action::Edit(
            Draft {
                team: team.clone(),
                original: Some(team.clone()),
                list: TeamList::Settings,
                list_index: index,
            },
            0,
        ),
    );
    view_team.details = std::iter::once(("Coordinator", &team.coordinator))
        .chain(
            team.subagents
                .iter()
                .map(|member| (member.capability.label(), &member.target)),
        )
        .map(|(role, target)| (role.into(), ui::target_label(target, labels), String::new()))
        .collect();
    let title = format!("Saved {}", team.name);
    let subtitle = if is_default {
        "Codex uses this team as the global default when entering Delegation unless the provider has an override."
    } else {
        "Choose this team from the model picker or set it as a default for Delegation."
    };
    let mut apply = ui::item("Use Team Now", Action::Apply(mode, team));
    apply.description = Some("Switch this chat to the saved team.".into());
    if !can_apply {
        apply.disabled_reason = Some("Wait for the chat to start.".into());
    }
    let mut items = vec![
        view_team,
        apply,
        ui::item("Provider Overrides", Action::ProviderOverrides(0)),
    ];
    if config.teams.len() > 1 {
        items.push(ui::item("Global Default", Action::GlobalDefault));
    }
    items.push(ui::item("Done", Action::Close));
    codex_settings::Menu {
        view_id: "team-setup-done",
        title,
        subtitle: Some(subtitle.into()),
        note: None,
        columns: None,
        initial_selected_idx: Some(items.len() - 1),
        items,
        is_searchable: false,
        on_cancel: None,
    }
}
