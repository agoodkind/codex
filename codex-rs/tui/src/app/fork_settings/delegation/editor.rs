use super::*;
use crate::app_event_sender::AppEventSender;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use codex_settings::subagent::Draft;
use codex_settings::subagent::MemberDraft;
use codex_settings::subagent::TeamRole;
use codex_settings::subagent::stage_delete;
use codex_settings::subagent::stage_save;
use uuid::Uuid;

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
                        coordinator: self.current_team_target(),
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
                    "Team Name".into(),
                    "Code Review".into(),
                    draft.team.name.clone(),
                    Some("This name identifies the team in Delegation settings and the model picker. Each team needs a unique name.".into()),
                    Box::new(move |name| send(&tx, Action::Named(draft.clone(), name))),
                )
                .with_submit_label("save")
                .with_back_button();
                view.set_keymap_bindings(&self.keymap);
                self.chat_widget.show_bottom_pane_view(Box::new(view));
                return Ok(());
            }
            Action::Named(mut draft, name) => {
                let name = name.trim();
                let error = if name.is_empty() || name.contains(['\r', '\n', '\t']) {
                    Some("Enter a team name on one line.".into())
                } else if config.teams.iter().any(|team| {
                    team.id != draft.team.id
                        && team.name.trim().to_lowercase() == name.to_lowercase()
                }) {
                    Some("Choose a unique team name.".into())
                } else {
                    draft.team.name = name.into();
                    None
                };
                self.show_team_editor(server, draft, 0, error, true).await;
                return Ok(());
            }
            Action::PickCoordinator(draft) => {
                let cancel = draft.clone();
                self.chat_widget.open_team_model_picker(
                    TeamRole::Coordinator,
                    Some(draft.team.coordinator.clone()),
                    move |target, tx| {
                        let mut draft = draft.clone();
                        draft.team.coordinator = target;
                        send(tx, Action::Edit(draft, 1));
                    },
                    move |tx| send(tx, Action::Edit(cancel.clone(), 1)),
                );
                return Ok(());
            }
            Action::AddMember(draft) => {
                self.pick_new_member_model(draft, None);
                return Ok(());
            }
            Action::PickNewMemberModel(draft) => {
                self.pick_new_member_model(draft.team, Some(draft.member));
                return Ok(());
            }
            Action::EditMember(draft, selected) => {
                let (labels, error) = self.delegation_labels(server, &config).await;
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
                        send(tx, Action::EditMember(draft, 0));
                    },
                    move |tx| send(tx, Action::EditMember(cancel.clone(), 0)),
                );
                return Ok(());
            }
            Action::Capability(draft) => {
                let (labels, _) = self.delegation_labels(server, &config).await;
                ui::capabilities(draft, &labels)
            }
            Action::SetCapability(mut draft, capability) => {
                draft.member.capability = capability;
                if draft.index == draft.team.team.subagents.len() {
                    draft.team.team.subagents.push(draft.member);
                    self.show_team_editor(server, draft.team, draft.index + 2, None, false)
                        .await;
                    return Ok(());
                }
                let (labels, error) = self.delegation_labels(server, &config).await;
                let mut view = ui::edit_member(draft, &labels, 1);
                show_menu_error(&mut view, error);
                view
            }
            Action::SaveMember(mut draft) => {
                let member = draft
                    .team
                    .team
                    .subagents
                    .get_mut(draft.index)
                    .ok_or_else(|| eyre!("Reopen the subagent editor."))?;
                *member = draft.member;
                self.show_team_editor(server, draft.team, draft.index + 2, None, false)
                    .await;
                return Ok(());
            }
            Action::RemoveMember(mut draft) => {
                ensure!(
                    draft.index < draft.team.team.subagents.len(),
                    "Reopen the subagent editor."
                );
                draft.team.team.subagents.remove(draft.index);
                self.show_team_editor(server, draft.team, draft.index + 2, None, false)
                    .await;
                return Ok(());
            }
            Action::Save(draft) => {
                let result = match stage_save(&mut config, &draft) {
                    Ok(()) => self.save_team_preferences(server, config).await,
                    Err(error) => Err(error),
                };
                match result {
                    Ok(()) if let TeamList::Guided(level) = draft.list => {
                        self.chat_widget.fork.team_setup = None;
                        self.after_team_setup(draft.team, level);
                    }
                    Ok(()) => match draft.list.open(draft.list_index) {
                        Action::Teams(list, selected) => {
                            self.show_agent_teams(server, list, selected, None).await
                        }
                        preference => {
                            self.delegation_preference_action(server, preference)
                                .await?
                        }
                    },
                    Err(error) => {
                        let selected = draft.team.subagents.len() + 3;
                        self.show_team_editor(
                            server,
                            draft,
                            selected,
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
                let selected = draft.team.subagents.len() + 4;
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
                let back_index = draft.team.subagents.len()
                    + 4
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
        let (labels, provider_error) = self.delegation_labels(server, &config).await;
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

    fn pick_new_member_model(&mut self, draft: Draft, member: Option<Member>) {
        let index = draft.team.subagents.len();
        let target = member.as_ref().map(|member| member.target.clone());
        let cancel = draft.clone();
        self.chat_widget.open_team_model_picker(
            TeamRole::Subagent,
            target,
            move |target, tx| {
                let member = Member {
                    id: member.as_ref().map_or_else(
                        || Uuid::new_v4().simple().to_string(),
                        |member| member.id.clone(),
                    ),
                    target,
                    capability: Capability::Balanced,
                };
                send(
                    tx,
                    Action::Capability(MemberDraft {
                        team: draft.clone(),
                        index,
                        member,
                    }),
                );
            },
            move |tx| send(tx, Action::Edit(cancel.clone(), index + 2)),
        );
    }
}

fn send(tx: &AppEventSender, action: Action) {
    tx.send(AppEvent::ForkSetting(ui::event(action)));
}
