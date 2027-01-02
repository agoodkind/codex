use super::*;
use crate::app_event_sender::AppEventSender;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use codex_settings::subagent::Draft;
use codex_settings::subagent::MemberDraft;
use codex_settings::subagent::RosterDraft;
use codex_settings::subagent::TeamRole;
use codex_settings::subagent::stage_delete;
use codex_settings::subagent::stage_save;
use uuid::Uuid;

#[cfg(test)]
mod tests;

impl App {
    pub(super) async fn delegation_editor_action(
        &mut self,
        server: &mut AppServerSession,
        action: Action,
    ) -> Result<()> {
        let mut config = self.local_settings.delegation.normalized();
        let replacement = match &action {
            Action::ConfirmReplacement(_, id) => Some(id.clone()),
            _ => None,
        };
        let view = match action {
            Action::NewTeam(list) => {
                let draft = Draft {
                    team: Team {
                        id: Uuid::new_v4().simple().to_string(),
                        name: String::new(),
                        coordinator: TeamTarget::default(),
                        subagents: Vec::new(),
                    },
                    original: None,
                    list,
                    list_index: config.teams.len(),
                };
                self.show_team_editor(server, draft, 0, None, false).await;
                return Ok(());
            }
            Action::Edit(draft, selected) => {
                self.show_team_editor(server, draft, selected, None, false)
                    .await;
                return Ok(());
            }
            Action::Name(draft) => {
                let tx = self.app_event_tx.clone();
                let mut view = CustomPromptView::new(
                    "Team Name (Optional)".into(),
                    "Code Review".into(),
                    draft.team.name.clone(),
                    Some("Leave this field blank to identify the team by its models. Enter a unique name to label it.".into()),
                    Box::new(move |name| send(&tx, Action::Named(draft.clone(), name))),
                )
                .allow_empty()
                .with_submit_label("save")
                .with_back_button();
                view.set_keymap_bindings(&self.keymap);
                self.chat_widget.show_bottom_pane_view(Box::new(view));
                return Ok(());
            }
            Action::Named(mut draft, name) => {
                let name = name.trim();
                let error = ui::team_name_error(&config, &draft.team.id, name);
                if error.is_none() {
                    draft.team.name = name.into();
                }
                self.show_team_editor(server, draft, 0, error.map(str::to_owned), true)
                    .await;
                return Ok(());
            }
            Action::PickCoordinator(draft) => {
                self.pick_coordinator_model(draft, None);
                return Ok(());
            }
            Action::PickCoordinatorModel(draft, target) => {
                self.pick_coordinator_model(draft, Some(target));
                return Ok(());
            }
            Action::EditCoordinator(draft, target, selected) => {
                let (labels, error) = self.team_editor_labels(server, &config, &draft).await;
                let mut view = ui::edit_coordinator(draft, target, &labels, selected);
                show_menu_error(&mut view, error);
                view
            }
            Action::PickCoordinatorEffort(draft, target, name) => {
                let cancel = draft.clone();
                self.chat_widget.open_team_effort_picker(
                    name,
                    target.clone(),
                    move |chosen, tx| {
                        send(
                            tx,
                            Action::EditCoordinator(draft.clone(), chosen, ui::MEMBER_EFFORT_ROW),
                        )
                    },
                    move |tx| {
                        send(
                            tx,
                            Action::EditCoordinator(
                                cancel.clone(),
                                target.clone(),
                                ui::MEMBER_EFFORT_ROW,
                            ),
                        )
                    },
                );
                return Ok(());
            }
            Action::SaveCoordinator(draft) => {
                self.show_team_editor(server, draft, 1, None, false).await;
                return Ok(());
            }
            Action::Roster(draft, selected) => {
                let (labels, error) = self.team_editor_labels(server, &config, &draft.team).await;
                let mut view = ui::roster(draft, &labels, selected);
                show_menu_error(&mut view, error);
                view
            }
            Action::SaveMember(mut draft) if draft.is_new() => {
                draft.roster.team.team.subagents.push(draft.member);
                let (labels, error) = self
                    .team_editor_labels(server, &config, &draft.roster.team)
                    .await;
                let mut view = ui::roster(draft.roster, &labels, draft.index + 1);
                show_menu_error(&mut view, error);
                view
            }
            Action::SaveMember(draft) => {
                self.show_team_editor(server, draft.roster.team, ui::ROSTER_ROW, None, false)
                    .await;
                return Ok(());
            }
            Action::AddMember(roster) => {
                self.pick_new_member_model(roster);
                return Ok(());
            }
            Action::EditMember(mut draft, selected) => {
                if !draft.is_new() {
                    draft.update_existing()?;
                }
                let (labels, error) = self
                    .team_editor_labels(server, &config, &draft.roster.team)
                    .await;
                let mut view = ui::edit_member(draft, &labels, selected);
                show_menu_error(&mut view, error);
                view
            }
            Action::PickMemberModel(draft) => {
                let cancel = draft.clone();
                self.chat_widget.open_team_model_picker(
                    TeamRole::Subagent,
                    Some(draft.member.target.clone()),
                    move |target, tx| {
                        let mut draft = draft.clone();
                        draft.member.target = target;
                        send(tx, Action::EditMember(draft, ui::MEMBER_MODEL_ROW));
                    },
                    move |tx| send(tx, Action::EditMember(cancel.clone(), ui::MEMBER_MODEL_ROW)),
                );
                return Ok(());
            }
            Action::PickMemberEffort(draft, name) => {
                let cancel = draft.clone();
                self.chat_widget.open_team_effort_picker(
                    name,
                    draft.member.target.clone(),
                    move |target, tx| {
                        let mut draft = draft.clone();
                        draft.member.target = target;
                        send(tx, Action::EditMember(draft, ui::MEMBER_EFFORT_ROW));
                    },
                    move |tx| {
                        send(
                            tx,
                            Action::EditMember(cancel.clone(), ui::MEMBER_EFFORT_ROW),
                        )
                    },
                );
                return Ok(());
            }
            Action::Capability(draft) => {
                let (labels, _) = self
                    .team_editor_labels(server, &config, &draft.roster.team)
                    .await;
                ui::capabilities(draft, &labels)
            }
            Action::RemoveMember(draft) => {
                let mut roster = draft.roster;
                let selected = roster.remove_member(draft.index)?;
                let (labels, error) = self.team_editor_labels(server, &config, &roster.team).await;
                let mut view = ui::roster(roster, &labels, selected);
                show_menu_error(&mut view, error);
                view
            }
            Action::UndoRemoval(mut roster) => {
                let selected = roster.undo_removal()?;
                let (labels, error) = self.team_editor_labels(server, &config, &roster.team).await;
                let mut view = ui::roster(roster, &labels, selected);
                show_menu_error(&mut view, error);
                view
            }
            Action::Save(draft) => {
                if let Some((selected, reason)) = ui::team_save_issue(&config, &draft) {
                    self.show_team_editor(server, draft, selected, Some(reason.into()), false)
                        .await;
                    return Ok(());
                }
                let saved = match stage_save(&mut config, &draft) {
                    Ok(team) => self
                        .save_team_preferences(server, config)
                        .await
                        .map(|()| team),
                    Err(error) => Err(error),
                };
                if let Ok(team) = &saved {
                    let name = ui::team_label(team, &self.team_labels());
                    self.chat_widget
                        .add_info_message(format!("Saved team {name}."), None);
                }
                match saved {
                    Ok(team) if let TeamList::Guided(level) = draft.list => {
                        self.chat_widget.fork.team_setup = None;
                        if !self.return_guided_team(team.clone(), level) {
                            self.after_team_setup(team, level);
                        }
                    }
                    Ok(team)
                        if draft.original.is_none()
                            && let TeamList::Chat(mode) = draft.list =>
                    {
                        send(&self.app_event_tx, Action::Apply(mode, team));
                    }
                    Ok(team)
                        if draft.original.is_none()
                            && let TeamList::Plan(thread, _, access) = draft.list =>
                    {
                        send(
                            &self.app_event_tx,
                            Action::ReturnToPlanTeams(thread, Some(team), access),
                        );
                    }
                    Ok(_) => match draft.list.open(draft.list_index) {
                        Action::Teams(list, selected) => {
                            self.show_agent_teams(server, list, selected, None).await
                        }
                        preference => {
                            self.delegation_preference_action(server, preference)
                                .await?
                        }
                    },
                    Err(error) => {
                        self.show_team_editor(
                            server,
                            draft,
                            usize::MAX,
                            Some(error.to_string()),
                            false,
                        )
                        .await;
                    }
                }
                return Ok(());
            }
            Action::Move(mut draft, down) => {
                let destination = ui::stage_move(&mut config, &draft.team.id, down)?;
                let error = match self.save_team_preferences(server, config).await {
                    Ok(()) => {
                        draft.list_index = destination;
                        None
                    }
                    Err(error) => Some(error.to_string()),
                };
                let selected = ui::TEAM_FIELDS;
                self.show_team_editor(server, draft, selected, error, false)
                    .await;
                return Ok(());
            }
            Action::ConfirmDelete(draft) | Action::ConfirmReplacement(draft, _) => {
                let Some(index) = config
                    .teams
                    .iter()
                    .position(|team| team.id == draft.team.id)
                else {
                    self.show_agent_teams(
                        server,
                        draft.list,
                        draft.list_index,
                        Some("This team was deleted. Reopen Agent Teams.".into()),
                    )
                    .await;
                    return Ok(());
                };
                let back_index = ui::TEAM_FIELDS
                    + usize::from(index > 0)
                    + usize::from(index + 1 < config.teams.len());
                let (labels, _) = self.delegation_labels(server, &config).await;
                match ui::confirm_delete(
                    &config,
                    draft.clone(),
                    replacement.as_deref(),
                    back_index,
                    &labels,
                ) {
                    Ok(view) => view,
                    Err(error) => {
                        self.show_agent_teams(
                            server,
                            draft.list,
                            draft.list_index,
                            Some(error.to_string()),
                        )
                        .await;
                        return Ok(());
                    }
                }
            }
            Action::Delete(draft, deletion) => {
                let result = match stage_delete(&mut config, &deletion) {
                    Ok(()) => self.save_team_preferences(server, config).await,
                    Err(error) => Err(error),
                };
                self.show_agent_teams(
                    server,
                    draft.list,
                    draft.list_index,
                    result.err().map(|error| error.to_string()),
                )
                .await;
                return Ok(());
            }
            _ => unreachable!("agent team editor action"),
        };
        self.chat_widget
            .show_selection_view(fork::delegation_view(view));
        Ok(())
    }

    async fn show_team_editor(
        &mut self,
        server: &AppServerSession,
        draft: Draft,
        selected: usize,
        error: Option<String>,
        replace: bool,
    ) {
        let config = self.local_settings.delegation.normalized();
        let (labels, provider_error) = self.team_editor_labels(server, &config, &draft).await;
        let mut view = ui::edit(&config, draft, &labels, selected);
        show_menu_error(&mut view, error.or(provider_error));
        let params = fork::delegation_view(view);
        if replace {
            self.chat_widget
                .replace_selection_view_if_present(ui::EDIT_TEAM, params);
        } else {
            self.chat_widget.show_selection_view(params);
        }
    }

    async fn team_editor_labels(
        &self,
        server: &AppServerSession,
        config: &Delegation,
        draft: &Draft,
    ) -> (ui::TeamLabels, Option<String>) {
        let (mut labels, provider_error) = self.delegation_labels(server, config).await;
        if matches!(draft.list, TeamList::Guided(_))
            && let Some(setup) = self.chat_widget.fork.team_setup.as_ref()
        {
            for (provider, models) in setup.team_labels().models {
                let display_names = labels.models.entry(provider).or_default();
                for (id, name) in models {
                    display_names.entry(id).or_insert(name);
                }
            }
        }
        (labels, provider_error)
    }

    fn pick_coordinator_model(&mut self, draft: Draft, target: Option<TeamTarget>) {
        let cancel = match &target {
            Some(current) => {
                Action::EditCoordinator(draft.clone(), current.clone(), ui::MEMBER_MODEL_ROW)
            }
            None => Action::Edit(draft.clone(), 1),
        };
        self.chat_widget.open_team_model_picker(
            TeamRole::Coordinator,
            target,
            move |target, tx| {
                send(
                    tx,
                    Action::EditCoordinator(draft.clone(), target, ui::MEMBER_MODEL_ROW),
                )
            },
            move |tx| send(tx, cancel.clone()),
        );
    }

    fn pick_new_member_model(&mut self, roster: RosterDraft) {
        let index = roster.team.team.subagents.len();
        let cancel = roster.clone();
        self.chat_widget.open_team_model_picker(
            TeamRole::Subagent,
            None,
            move |target, tx| {
                let member = Member {
                    id: Uuid::new_v4().simple().to_string(),
                    target,
                    capability: Capability::Balanced,
                };
                send(
                    tx,
                    Action::EditMember(
                        MemberDraft {
                            roster: roster.clone(),
                            index,
                            member,
                        },
                        ui::MEMBER_MODEL_ROW,
                    ),
                );
            },
            move |tx| send(tx, Action::Roster(cancel.clone(), index)),
        );
    }
}

fn send(tx: &AppEventSender, action: Action) {
    tx.send(AppEvent::ForkSetting(ui::event(action)));
}
