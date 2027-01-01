use super::*;

pub const EDIT_TEAM: &str = "delegation-edit-team";

const EDIT_TIMING: &str = "Changes apply the next time this team becomes active. Chats already using this team keep their current settings. Sending another message does not apply these edits.";

pub fn edit(config: &Delegation, draft: Draft, labels: &TeamLabels, selected: usize) -> Menu {
    let guided = matches!(draft.list, TeamList::Guided(_));
    let back = draft.list.clone().open(draft.list_index);
    let index = config
        .teams
        .iter()
        .position(|team| team.id == draft.team.id);
    let is_saved = draft.original.is_some();
    let mut name = value(
        "Name",
        if draft.team.name.is_empty() {
            "Enter a Name".into()
        } else {
            draft.team.name.clone()
        },
        if is_saved {
            "Change the team name."
        } else {
            "Give the team a unique name."
        },
        Action::Name(draft.clone()),
    );
    name.dismiss_on_select = false;
    let mut items = vec![
        name,
        value(
            "Coordinator",
            target_label(&draft.team.coordinator, labels),
            COORDINATOR_DESCRIPTION,
            Action::PickCoordinator(draft.clone()),
        ),
    ];
    for (index, member) in draft.team.subagents.iter().enumerate() {
        items.push(value(
            member.capability.label(),
            target_label(&member.target, labels),
            capability_description(member.capability),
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
    items.push(describe(
        item("Add Subagent", Action::AddMember(draft.clone())),
        if is_saved {
            "Add another member to the team."
        } else {
            "Choose a model and its capabilities."
        },
    ));
    if !draft.team.subagents.is_empty() {
        items[2].section = Some("Subagents".into());
    }
    let can_save = !draft.team.name.trim().is_empty() && !draft.team.subagents.is_empty();
    let save_description = if !can_save {
        "A team requires a name and at least one subagent."
    } else if is_saved {
        "Save changes to this team."
    } else if config.teams.is_empty() {
        "Save this team as the global default."
    } else {
        "Save this team for use in any chat."
    };
    items.push(Choice {
        disabled_reason: (!can_save).then(|| save_description.into()),
        ..describe(
            item("Save Team", Action::Save(draft.clone())),
            save_description,
        )
    });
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
            item("Delete Team", Action::ConfirmDelete(draft)),
            "Remove this team from Delegation.",
        ));
    }
    let title = if is_saved { "Edit Team" } else { "New Team" };
    let mut result = menu(EDIT_TEAM, title, items, selected, back);
    result.subtitle = Some(if guided {
        "Codex suggested this team based on your answers. Select an agent to change its model or reasoning effort."
    } else if is_saved {
        "Changes to this team apply to every account that uses it. Subagents already working keep their current settings."
    } else {
        "A team can include different models for different tasks. The coordinator decides which subagent handles each task."
    }.into());
    result.note = Some(
        if is_saved {
            EDIT_TIMING
        } else {
            "The team becomes available as soon as it is saved."
        }
        .into(),
    );
    describe_back(
        &mut result,
        if guided {
            "Return to the recommendation."
        } else {
            "Discard unsaved changes."
        },
    );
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
                "Change the model and reasoning effort.",
                Action::PickMemberModel(draft.clone()),
            ),
            value(
                "Capability",
                draft.member.capability.label().into(),
                "Change the type of work this agent handles.",
                Action::Capability(draft.clone()),
            ),
            describe(
                item("Save Changes", Action::SaveMember(draft.clone())),
                "Update this member in the team editor.",
            ),
            describe(
                item("Remove Subagent", Action::RemoveMember(draft)),
                "Remove this member from the team.",
            ),
        ],
        selected,
        back,
    );
    result.subtitle = Some("The model performs the work. The capability tells the coordinator which tasks this subagent is best suited for.".into());
    result.note = Some(EDIT_TIMING.into());
    describe_back(&mut result, "Discard unsaved changes.");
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
        "{target}\nThe coordinator uses each subagent’s capability to decide which tasks to assign to it. The model and reasoning effort stay the same."
    ));
    result.columns = Some(("Capability", "Best For", "Example"));
    result.note = Some("A team can include multiple subagents with the same capability.".into());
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
                    &candidate.name,
                    candidate,
                    labels,
                    Action::ConfirmReplacement(draft.clone(), candidate.id.clone()),
                )
            })
            .collect::<Vec<_>>();
        let subtitle = format!(
            "{} is the global default. Another team must replace it before Codex can delete it.",
            team.name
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
    let name = &deletion.team.name;
    let title = format!("Delete {name}?");
    let (subtitle, description, back, back_description) = if let Some(replacement) =
        &deletion.replacement
    {
        (
            format!(
                "{} will become the global default. All providers that use {name} will use {} instead.",
                replacement.name, replacement.name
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
                        default.name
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
