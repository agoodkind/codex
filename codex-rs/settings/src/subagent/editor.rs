use super::*;

pub const EDIT_TEAM: &str = "delegation-edit-team";
pub const ROSTER_ROW: usize = 2;
pub const TEAM_FIELDS: usize = 3;
pub const MEMBER_MODEL_ROW: usize = 0;
pub const MEMBER_EFFORT_ROW: usize = 1;
pub const MEMBER_CAPABILITY_ROW: usize = 2;

#[derive(Clone, Debug)]
pub struct RosterDraft {
    pub team: Draft,
    removed: Option<(usize, Member)>,
}

impl RosterDraft {
    pub fn new(team: Draft) -> Self {
        Self {
            team,
            removed: None,
        }
    }

    pub fn remove_member(&mut self, index: usize) -> color_eyre::Result<usize> {
        color_eyre::eyre::ensure!(
            index < self.team.team.subagents.len(),
            "Reopen the subagent editor."
        );
        let member = self.team.team.subagents.remove(index);
        self.removed = Some((index, member));
        Ok(self.team.team.subagents.len() + 1)
    }

    pub fn undo_removal(&mut self) -> color_eyre::Result<usize> {
        let (index, member) = self
            .removed
            .take()
            .ok_or_else(|| color_eyre::eyre::eyre!("There is no subagent removal to undo."))?;
        self.team.team.subagents.insert(index, member);
        Ok(index)
    }
}

impl MemberDraft {
    pub fn update_existing(&mut self) -> color_eyre::Result<()> {
        let member = self
            .roster
            .team
            .team
            .subagents
            .get_mut(self.index)
            .ok_or_else(|| color_eyre::eyre::eyre!("Reopen the subagent editor."))?;
        *member = self.member.clone();
        Ok(())
    }
}

pub fn edit(config: &Delegation, draft: Draft, labels: &TeamLabels, selected: usize) -> Menu {
    let guided = matches!(draft.list, TeamList::Guided(_));
    let back = if matches!(draft.list, TeamList::Chat(_)) && config.teams.is_empty() {
        Action::ReturnToPanel(1)
    } else {
        draft.list.clone().open(draft.list_index)
    };
    let index = config
        .teams
        .iter()
        .position(|team| team.id == draft.team.id);
    let saved_name = draft
        .original
        .as_ref()
        .map(|saved| team_label(saved, labels));
    let mut name = value(
        "Name (Optional)",
        if draft.team.name.trim().is_empty() {
            "Add a Name".into()
        } else {
            draft.team.name.clone()
        },
        "Leave blank to use the model names.",
        Action::Name(draft.clone()),
    );
    name.dismiss_on_select = false;
    let mut items = vec![
        name,
        value(
            "Coordinator",
            if draft.team.coordinator.is_configured() {
                format!("{} ›", target_label(&draft.team.coordinator, labels))
            } else {
                "Choose a Model ›".into()
            },
            COORDINATOR_DESCRIPTION,
            Action::PickCoordinator(draft.clone()),
        ),
        value(
            "Subagents",
            if draft.team.subagents.is_empty() {
                "Choose Models ›".into()
            } else {
                format!("{} ›", draft.team.subagents.len())
            },
            if draft.team.subagents.is_empty() {
                "Add models to carry out tasks."
            } else {
                "Add, edit, or remove subagents."
            },
            Action::Roster(RosterDraft::new(draft.clone()), 0),
        ),
    ];
    let save_description = if let Some(name) = &saved_name {
        format!("Save changes to {name}.")
    } else if config.teams.is_empty() {
        "Save the first team as the global default.".into()
    } else {
        "Save this team for use in any chat.".into()
    };
    let title = if let Some(name) = &saved_name {
        format!("Edit {name}")
    } else {
        "New Team".into()
    };
    let subtitle = if guided {
        "Review the recommended coordinator and subagents before saving.".into()
    } else if saved_name.is_some() {
        let name = team_label(&draft.team, labels);
        format!("After saving, select {name} again to use the changes in this chat.")
    } else {
        "Choose a coordinator and at least one subagent.".into()
    };
    if let Some(index) = index {
        if index > 0 {
            items.push(describe(
                item("Move Up", Action::Move(draft.clone(), false)),
                "Change the order of the team list.",
            ));
        }
        if index + 1 < config.teams.len() {
            items.push(describe(
                item("Move Down", Action::Move(draft.clone(), true)),
                "Change the order of the team list.",
            ));
        }
        items.push(describe(
            item("Delete Team", Action::ConfirmDelete(draft.clone())),
            "Remove this team from Delegation.",
        ));
    }
    items.push(describe(
        item("Save Team", Action::Save(draft)),
        save_description,
    ));
    let selected = selected.min(items.len() - 1);
    let mut result = menu(EDIT_TEAM, &title, items, selected, back);
    result.subtitle = Some(subtitle);
    result
}

pub fn roster(draft: RosterDraft, labels: &TeamLabels, selected: usize) -> Menu {
    let team = &draft.team.team;
    let name = team.name.trim();
    let title = if name.is_empty() {
        "Subagents".into()
    } else {
        format!("{name} › Subagents")
    };
    let mut items = team
        .subagents
        .iter()
        .enumerate()
        .map(|(index, member)| {
            value(
                &target_label(&member.target, labels),
                member.capability.label().into(),
                capability_description(member.capability),
                Action::EditMember(
                    MemberDraft {
                        roster: draft.clone(),
                        index,
                        member: member.clone(),
                    },
                    MEMBER_MODEL_ROW,
                ),
            )
        })
        .collect::<Vec<_>>();
    items.push(describe(
        item("Add Subagent", Action::AddMember(draft.clone())),
        "Choose a model and its capability.",
    ));
    let subtitle = if let Some((_, removed)) = &draft.removed {
        let model = model_name(&removed.target, labels);
        items.push(value(
            "Undo Removal",
            model.into(),
            "Restore this subagent.",
            Action::UndoRemoval(draft.clone()),
        ));
        if name.is_empty() {
            format!("Select Save Team to remove {model}, or undo the removal here.")
        } else {
            format!("Select Save Team to remove {model} from {name}, or undo the removal here.")
        }
    } else if team.subagents.is_empty() {
        "Add at least one subagent. Each can use a different provider.".into()
    } else {
        "Select a model to change its settings or remove it from the team.".into()
    };
    let columns = (!team.subagents.is_empty() || draft.removed.is_some()).then_some((
        "Model",
        "Capability",
        "Description",
    ));
    let mut result = menu(
        "delegation-subagents",
        &title,
        items,
        selected,
        Action::Edit(draft.team, ROSTER_ROW),
    );
    result.subtitle = Some(subtitle);
    result.columns = columns;
    result
}

fn reasoning_effort_label(effort: Option<&ReasoningEffort>) -> String {
    match effort {
        Some(ReasoningEffort::XHigh) => "Extra High".into(),
        Some(ReasoningEffort::Custom(effort)) => effort.clone(),
        Some(effort) => {
            let mut chars = effort.as_str().chars();
            let first = chars.next().expect("built-in reasoning effort");
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str())
        }
        None => "Model Default".into(),
    }
}

pub fn edit_member(draft: MemberDraft, labels: &TeamLabels, selected: usize) -> Menu {
    let back = Action::Roster(draft.roster.clone(), draft.index);
    let save = Action::SaveMember(draft.roster.team.clone());
    let name = draft.roster.team.team.name.trim();
    let subtitle = "Capability helps the coordinator choose who handles a task. Reasoning effort controls how long the model thinks about it.".to_owned();
    let removal_description = if name.is_empty() {
        "Remove this model from the team.".into()
    } else {
        format!("Remove this model from {name}.")
    };
    let model = model_name(&draft.member.target, labels);
    let mut result = menu(
        "delegation-edit-member",
        &format!("Edit Subagent · {model}"),
        vec![
            value(
                "Model",
                format!("{} ›", model_label(&draft.member.target, labels)),
                "Change the provider or model.",
                Action::PickMemberModel(draft.clone()),
            ),
            value(
                "Reasoning Effort",
                format!(
                    "{} ›",
                    reasoning_effort_label(draft.member.target.reasoning_effort.as_ref())
                ),
                "Adjust how long this model reasons.",
                Action::PickMemberEffort(draft.clone(), model.into()),
            ),
            value(
                "Capability",
                format!("{} ›", draft.member.capability.label()),
                "Choose the tasks this model handles.",
                Action::Capability(draft.clone()),
            ),
            describe(
                item("Remove Subagent", Action::RemoveMember(draft)),
                removal_description,
            ),
            item("Save Subagent", save),
        ],
        selected,
        back,
    );
    result.subtitle = Some(subtitle);
    result
}

pub fn capabilities(draft: MemberDraft, labels: &TeamLabels) -> Menu {
    let target = target_label(&draft.member.target, labels);
    let is_new = draft.index == draft.roster.team.team.subagents.len();
    let back = if is_new {
        Action::PickNewMemberModel(draft.clone())
    } else {
        Action::EditMember(draft.clone(), MEMBER_CAPABILITY_ROW)
    };
    let items = Capability::ALL
        .into_iter()
        .map(|capability| {
            let (best_for, example) = match capability {
                Capability::Speed => ("Quick, simple tasks", "Find where a function is called."),
                Capability::Balanced => ("Everyday coding", "Implement a feature and write tests."),
                Capability::Deep => ("Complex problems", "Diagnose an intermittent failure."),
            };
            Choice {
                is_current: !is_new && capability == draft.member.capability,
                ..value(
                    capability.label(),
                    best_for.into(),
                    example,
                    Action::SetCapability(draft.clone(), capability),
                )
            }
        })
        .collect::<Vec<_>>();
    let selected = items
        .iter()
        .position(|item| item.is_current)
        .unwrap_or_default();
    let mut result = menu(
        "delegation-capability",
        "Subagent Capability",
        items,
        selected,
        back,
    );
    result.subtitle = Some(format!(
        "Choose the tasks the coordinator assigns to {target}."
    ));
    result.columns = Some(("Capability", "Best For", "Example"));
    result
}

pub fn confirm_delete(
    config: &Delegation,
    draft: Draft,
    replacement: Option<&str>,
    back_index: usize,
    labels: &TeamLabels,
) -> color_eyre::Result<Menu> {
    let team = saved_team_for_deletion(config, &draft)?;
    if replacement.is_none()
        && config.default_team.as_ref() == Some(&team.id)
        && config.teams.len() > 1
    {
        let items = config
            .teams
            .iter()
            .filter(|candidate| candidate.id != team.id)
            .map(|candidate| {
                team_choice(
                    &team_title(candidate, labels),
                    candidate,
                    labels,
                    Action::ConfirmReplacement(draft.clone(), candidate.id.clone()),
                )
            })
            .collect::<Vec<_>>();
        let subtitle = format!(
            "{} is the global default. Another team must replace it before Codex can delete it.",
            team_title(team, labels)
        );
        let back_index_in_picker = items.len();
        let mut result = menu(
            "delegation-replace-default",
            "Replace Global Default",
            items,
            back_index_in_picker,
            Action::Edit(draft, back_index),
        );
        result.columns = Some(TEAM_COLUMNS);
        result.subtitle = Some(subtitle);
        return Ok(result);
    }

    let deletion = prepare_deletion(config, team, replacement)?;
    let name = team_label(&deletion.team, labels);
    let title = format!("Delete {name}?");
    let (subtitle, description, back, back_description) = if let Some(replacement) =
        &deletion.replacement
    {
        let replacement = team_label(replacement, labels);
        (
            format!(
                "{replacement} will become the global default. All providers that use {name} will use {replacement} instead."
            ),
            format!("Replace the default and delete {name}."),
            Action::ConfirmDelete(draft.clone()),
            "Keep the current settings.",
        )
    } else {
        let mut subtitle = format!("Deleting {name} removes it from all accounts.");
        match &deletion.default_team {
            Some(default) if default.id == deletion.team.id => {
                subtitle.push_str(" Create another team before entering Delegation again.");
            }
            Some(default) => {
                for provider in &deletion.overrides {
                    let provider = labels.providers.get(provider).unwrap_or(provider);
                    subtitle.push_str(&format!(
                        " {provider} will use the global default, {}.",
                        team_label(default, labels)
                    ));
                }
            }
            None => {}
        }
        (
            subtitle,
            format!("Permanently delete {name}."),
            Action::Edit(draft.clone(), back_index),
            "Keep this team.",
        )
    };
    let mut result = menu(
        "delegation-delete-team",
        &title,
        vec![describe(
            item("Delete Team", Action::Delete(draft, Box::new(deletion))),
            description,
        )],
        1,
        back,
    );
    result.subtitle = Some(subtitle);
    describe_back(&mut result, back_description);
    Ok(result)
}
