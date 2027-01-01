use super::*;

pub const EDIT_TEAM: &str = "delegation-edit-team";

pub fn edit(config: &Delegation, draft: Draft, labels: &TeamLabels, selected: usize) -> Menu {
    let back = draft.list.clone().open(draft.list_index);
    let index = config
        .teams
        .iter()
        .position(|team| team.id == draft.team.id);
    let mut name = value(
        "Name",
        if draft.team.name.is_empty() {
            "Enter a Name".into()
        } else {
            draft.team.name.clone()
        },
        Action::Name(draft.clone()),
    );
    name.dismiss_on_select = false;
    let mut items = vec![
        name,
        value(
            "Coordinator",
            target_label(&draft.team.coordinator, labels),
            Action::PickCoordinator(draft.clone()),
        ),
    ];
    for (index, member) in draft.team.subagents.iter().enumerate() {
        items.push(value(
            member.capability.label(),
            target_label(&member.target, labels),
            Action::EditMember(
                MemberDraft {
                    team: draft.clone(),
                    index,
                    member: member.clone(),
                },
                0,
            ),
        ));
    }
    items.push(item("Add Subagent", Action::AddMember(draft.clone())));
    let guidance = if draft.team.name.trim().is_empty() {
        "Name the team and add at least one subagent. The coordinator starts with this chat’s model."
    } else if draft.team.subagents.is_empty() {
        "Choose Add Subagent to select a model and the kinds of tasks it should handle."
    } else if index.is_some() {
        "Select a member to make changes. Saving updates the team for every account that uses it."
    } else if config.teams.is_empty() {
        "Add another subagent or save this team as the global default."
    } else {
        "Save this team to make it available in any chat. Existing defaults stay the same."
    };
    items.push(Choice {
        disabled_reason: if draft.team.name.trim().is_empty() {
            Some("Enter a team name.".into())
        } else if draft.team.subagents.is_empty() {
            Some("Add at least one subagent.".into())
        } else {
            None
        },
        ..item("Save Team", Action::Save(draft.clone()))
    });
    if let Some(index) = index {
        if index > 0 {
            items.push(item("Move Up", Action::Move(draft.clone(), false)));
        }
        if index + 1 < config.teams.len() {
            items.push(item("Move Down", Action::Move(draft.clone(), true)));
        }
        items.push(item("Delete Team", Action::ConfirmDelete(draft)));
    }
    let title = if index.is_some() {
        "Edit Team"
    } else {
        "New Team"
    };
    let mut result = menu(EDIT_TEAM, title, items, selected, back);
    result.subtitle = Some(guidance.into());
    result
}

pub fn edit_member(draft: MemberDraft, labels: &TeamLabels, selected: usize) -> Menu {
    let back = Action::Edit(draft.team.clone(), draft.index + 2);
    let mut result = menu(
        "delegation-edit-member",
        "Edit Subagent",
        vec![
            value(
                "Model",
                target_label(&draft.member.target, labels),
                Action::PickMemberModel(draft.clone()),
            ),
            value(
                "Capability",
                draft.member.capability.label().into(),
                Action::Capability(draft.clone()),
            ),
            item("Save Changes", Action::SaveMember(draft.clone())),
            item("Remove Subagent", Action::RemoveMember(draft)),
        ],
        selected,
        back,
    );
    result.subtitle = Some("Choose a model, reasoning effort and type of work. Select Save Team in the team editor to keep the changes.".into());
    result
}

pub fn capabilities(draft: MemberDraft, labels: &TeamLabels) -> Menu {
    let target = target_label(&draft.member.target, labels);
    let is_new = draft.index == draft.team.team.subagents.len();
    let back = if is_new {
        Action::PickNewMemberModel(draft.clone())
    } else {
        Action::EditMember(draft.clone(), 1)
    };
    let items = Capability::ALL
        .into_iter()
        .map(|capability| Choice {
            is_current: !is_new && capability == draft.member.capability,
            ..value(
                capability.label(),
                capability.description().into(),
                Action::SetCapability(draft.clone(), capability),
            )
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
        "{target}\nChoose which tasks suit this subagent. This choice does not change reasoning effort."
    ));
    result
}

pub fn confirm_delete(
    config: &Delegation,
    draft: Draft,
    replacement: bool,
    back_index: usize,
    providers: &ProviderNames,
) -> Menu {
    let id = &draft.team.id;
    let needs_replacement = config.default_team.as_ref() == Some(id) && config.teams.len() > 1;
    let items = if replacement && needs_replacement {
        config
            .teams
            .iter()
            .filter(|team| &team.id != id)
            .map(|team| {
                item(
                    team.name.clone(),
                    Action::Delete(draft.clone(), Some(team.id.clone())),
                )
            })
            .collect()
    } else if needs_replacement {
        vec![item(
            "Choose Replacement",
            Action::ReplaceDeleted(draft.clone()),
        )]
    } else {
        vec![item("Delete Team", Action::Delete(draft.clone(), None))]
    };
    let back = if replacement {
        Action::ConfirmDelete(draft.clone())
    } else {
        Action::Edit(draft.clone(), back_index)
    };
    let mut result = menu(
        "delegation-delete-team",
        if replacement {
            "Replace Global Default"
        } else {
            "Delete Team"
        },
        items,
        0,
        back,
    );
    if replacement {
        result.subtitle = Some(format!(
            "Selecting a replacement makes it the global default and deletes {}.",
            draft.team.name
        ));
    } else if needs_replacement {
        result.subtitle = Some(format!(
            "{} is the global default. Choose a replacement before deleting this team.",
            draft.team.name
        ));
    } else {
        result.subtitle = Some(format!(
            "Delete {}? This removes the team from every account. Existing workers can finish their tasks.",
            draft.team.name
        ));
    }
    let affected = config
        .provider_overrides
        .iter()
        .filter(|(_, override_id)| *override_id == id)
        .map(|(provider, _)| providers.get(provider).unwrap_or(provider).as_str())
        .collect::<Vec<_>>();
    if !affected.is_empty() {
        let names = affected.join(", ");
        result
            .subtitle
            .as_mut()
            .expect("delete prompt")
            .push_str(&format!(" Codex will clear overrides for {names}."));
    }
    result
}
