use super::*;
use codex_protocol::delegation::CoordinationLevel;

fn team() -> Team {
    let target = TeamTarget {
        provider: "openai".into(),
        model: "lead".into(),
        reasoning_effort: Some(ReasoningEffort::High),
    };
    Team {
        id: "lead-team".into(),
        name: "Lead Team".into(),
        coordinator: target.clone(),
        subagents: vec![
            Member {
                id: "first".into(),
                target: target.clone(),
                capability: Capability::Speed,
            },
            Member {
                id: "second".into(),
                target: TeamTarget {
                    provider: "work".into(),
                    model: "helper".into(),
                    reasoning_effort: None,
                },
                capability: Capability::Speed,
            },
        ],
    }
}

#[test]
fn ag_team_picker_lists_every_member_and_uses_provider_display_names() {
    let team = team();
    let config = Delegation {
        teams: vec![team.clone()],
        default_team: Some(team.id.clone()),
        ..Default::default()
    };
    let labels = TeamLabels {
        providers: ProviderNames::from([
            ("openai".into(), "OpenAI".into()),
            ("work".into(), "Work Gateway".into()),
        ]),
        models: BTreeMap::from([(
            "openai".into(),
            BTreeMap::from([("lead".into(), "Lead Model".into())]),
        )]),
    };
    let mode = ModeKind::DelegationWeb;
    let settings = list(&config, None, TeamList::Settings, &labels, 0, false);
    assert_eq!(settings.title, "Manage Teams");
    assert_eq!(settings.items[0].value.as_deref(), Some("Global Default"));
    assert_eq!(
        settings.items[0].description.as_deref(),
        Some("Lead Model / Lead Model, helper")
    );
    let plan = list(
        &config,
        None,
        TeamList::Plan(ThreadId::new(), None, None),
        &labels,
        0,
        false,
    );
    assert_eq!(
        plan.items[0].details,
        [
            (
                "Coordinator".into(),
                "OpenAI / Lead Model (High)".into(),
                "Assigns tasks and reviews results.".into()
            ),
            (
                "Speed".into(),
                "OpenAI / Lead Model (High)".into(),
                "Handles quick and simple tasks.".into()
            ),
            (
                "Speed".into(),
                "Work Gateway / helper (Model Default)".into(),
                "Handles quick and simple tasks.".into()
            ),
        ]
    );
    let chat = list(&config, Some(&team), TeamList::Chat(mode), &labels, 0, true);
    let row = &chat.items[0];
    assert_eq!(chat.title, "Switch Teams");
    assert_eq!(row.name, "Lead Team");
    assert!(row.is_current);
    assert_eq!(chat.columns, Some(("Team", "Coordinator", "Subagents")));
    assert_eq!(row.value.as_deref(), Some("OpenAI / Lead Model"));
    assert_eq!(row.description.as_deref(), Some("Lead Model, helper"));
    assert!(
        matches!(&row.event, Event::Delegation(action) if matches!(action.as_ref(), Action::Apply(selected_mode, selected) if *selected_mode == mode && selected == &team))
    );
    let member = team.subagents[0].clone();
    let picker = capabilities(
        MemberDraft {
            roster: RosterDraft::new(Draft {
                team,
                original: None,
                list: TeamList::Settings,
                list_index: 0,
            }),
            index: 0,
            member,
        },
        &labels,
    );
    assert!(
        picker
            .subtitle
            .as_deref()
            .is_some_and(|text| text.contains("OpenAI / Lead Model (High)"))
    );
}

#[test]
fn ag_empty_team_preferences_open_the_editor_with_their_own_return_destination() {
    let config = Delegation::default();
    let labels = TeamLabels::default();
    let teams = list(&config, None, TeamList::Settings, &labels, 0, false);
    assert!(
        matches!(&teams.items[0].event, Event::Delegation(action) if matches!(action.as_ref(), Action::NewTeam(TeamList::Settings)))
    );
    assert!(
        matches!(&teams.items[1].event, Event::Delegation(action) if matches!(action.as_ref(), Action::PanelSetup(TeamList::Settings)))
    );
    let global = choose_preference(&config, None, &labels);
    let overrides = provider_overrides(&config, &labels, 0);
    let draft_for = |view: &Menu| {
        assert_eq!(view.items[0].name, "New Team");
        let Event::Delegation(action) = &view.items[0].event else {
            panic!("expected a team action")
        };
        let Action::NewTeam(list) = action.as_ref() else {
            panic!("expected a new team action")
        };
        edit(
            &config,
            Draft {
                team: team(),
                original: None,
                list: list.clone(),
                list_index: 0,
            },
            &labels,
            0,
        )
    };
    assert!(
        matches!(draft_for(&global).on_cancel, Some(Event::Delegation(action)) if matches!(*action, Action::GlobalDefault))
    );
    assert!(
        matches!(draft_for(&overrides).on_cancel, Some(Event::Delegation(action)) if matches!(*action, Action::ProviderOverrides(0)))
    );
}

#[test]
fn ag_provider_overrides_identify_the_inherited_team() {
    let team = team();
    let config = Delegation {
        default_team: Some(team.id.clone()),
        teams: vec![team],
        ..Default::default()
    };
    let labels = TeamLabels {
        providers: ProviderNames::from([("openai".into(), "OpenAI".into())]),
        ..Default::default()
    };
    let view = provider_overrides(&config, &labels, 0);
    assert_eq!(view.items[0].value.as_deref(), Some("Lead Team"));
    assert_eq!(view.items[0].description.as_deref(), Some("Global Default"));
}

#[test]
fn ag_plan_requires_a_level_and_opens_allowed_tools_separately() {
    let thread = ThreadId::new();
    let team = team();
    let labels = TeamLabels::default();
    let incomplete = plan(thread, Some(team.clone()), None, &labels, 0);
    assert_eq!(
        incomplete.items[2].disabled_reason.as_deref(),
        Some("Choose a delegation level first.")
    );
    assert!(
        matches!(&incomplete.on_cancel, Some(Event::Delegation(action)) if matches!(action.as_ref(), Action::ReopenPlan(owner) if *owner == thread))
    );
    assert!(
        matches!(&incomplete.items[1].event, Event::Delegation(action) if matches!(action.as_ref(), Action::ChoosePlanAccess(owner, Some(selected), None) if *owner == thread && selected == &team))
    );
    let access = CoordinationLevel::Review.suggested();
    let complete = plan(thread, Some(team.clone()), Some(access), &labels, 1);
    assert!(
        matches!(&complete.items[2].event, Event::Delegation(action) if matches!(action.as_ref(), Action::PlanAccess(owner, Some(selected), selected_access) if *owner == thread && selected == &team && *selected_access == access))
    );
    assert_eq!(complete.items[2].name, "Allowed Tools");
    assert_eq!(complete.items[2].value.as_deref(), Some("Inspect Files"));
    assert!(
        matches!(&complete.items[3].event, Event::Delegation(action) if matches!(action.as_ref(), Action::LaunchPlan(owner, selected, confirmed_access) if *owner == thread && selected == &team && *confirmed_access == access))
    );
    assert_eq!(complete.items[3].name, "Implement Plan");
    assert!(complete.items[3].disabled_reason.is_none());
    assert_eq!(
        plan(thread, None, Some(access), &labels, 1).items[3]
            .disabled_reason
            .as_deref(),
        Some("Choose an agent team first.")
    );
}

#[test]
fn ag_team_titles_use_model_display_names_for_named_and_unnamed_teams() {
    let mut team = team();
    team.name = "Myteam 123".into();
    let labels = TeamLabels {
        models: BTreeMap::from([
            (
                "openai".into(),
                BTreeMap::from([("lead".into(), "Astra".into())]),
            ),
            (
                "work".into(),
                BTreeMap::from([("helper".into(), "Luna".into())]),
            ),
        ]),
        ..Default::default()
    };
    team.subagents[0].target.model = "Sonnet".into();
    assert_eq!(
        team_title(&team, &labels),
        "Myteam 123 (Astra / Sonnet, Luna)"
    );
    assert_eq!(team_label(&team, &labels), "Myteam 123");

    team.name.clear();
    team.coordinator.model = "Neon".into();
    team.subagents[0].target.model = "Helium".into();
    let more = team.subagents.pop().unwrap();
    assert_eq!(team_title(&team, &labels), "Neon / Helium");
    assert_eq!(team_label(&team, &labels), "Neon / Helium");
    team.subagents.extend([more.clone(), more]);
    assert_eq!(
        team_title(&team, &labels),
        "Neon / Helium, +2 more subagents"
    );
}

#[test]
fn ag_manual_team_save_focuses_required_fields_and_accepts_a_cleared_name() -> color_eyre::Result<()>
{
    let mut config = Delegation::default();
    let mut draft = Draft {
        team: Team {
            id: "manual".into(),
            name: String::new(),
            coordinator: TeamTarget::default(),
            subagents: Vec::new(),
        },
        original: None,
        list: TeamList::Settings,
        list_index: 0,
    };
    let labels = TeamLabels::default();
    let menu = edit(&config, draft.clone(), &labels, 3);
    assert_eq!(menu.items[0].name, "Name (Optional)");
    assert_eq!(menu.items[1].value.as_deref(), Some("Choose a Model ›"));
    assert_eq!(menu.items[ROSTER_ROW].name, "Subagents");
    assert_eq!(
        menu.items[ROSTER_ROW].value.as_deref(),
        Some("Choose Models ›")
    );
    let save = &menu.items[menu.items.len() - 2];
    assert_eq!(save.name, "Save Team");
    assert!(save.disabled_reason.is_none());

    assert_eq!(
        team_save_issue(&config, &draft),
        Some((1, "Choose a coordinator before saving the team."))
    );
    let chosen = team();
    draft.team.coordinator = chosen.coordinator;
    assert_eq!(
        team_save_issue(&config, &draft),
        Some((
            ROSTER_ROW,
            "Add at least one subagent before saving the team."
        ))
    );
    draft.team.subagents = chosen.subagents;
    let configured_target = std::mem::take(&mut draft.team.subagents[1].target);
    assert_eq!(
        team_save_issue(&config, &draft),
        Some((ROSTER_ROW, "Choose a model for each subagent."))
    );
    draft.team.subagents[1].target = configured_target;
    let unnamed = stage_save(&mut config, &draft)?;
    assert!(unnamed.name.is_empty());
    assert_eq!(config.default_team.as_deref(), Some(unnamed.id.as_str()));

    draft.original = Some(unnamed.clone());
    draft.team.name = "  Code Review  ".into();
    let named = stage_save(&mut config, &draft)?;
    assert_eq!(named.name, "Code Review");
    draft.original = Some(named);
    draft.team.name.clear();
    assert_eq!(stage_save(&mut config, &draft)?, unnamed);
    assert_eq!(config.teams, [unnamed]);
    Ok(())
}

#[test]
fn ag_roster_undo_restores_only_the_last_removed_subagent() -> color_eyre::Result<()> {
    let team = team();
    let second = team.subagents[1].clone();
    let mut draft = RosterDraft::new(Draft {
        team,
        original: None,
        list: TeamList::Settings,
        list_index: 0,
    });
    draft.remove_member(0)?;
    let focus = draft.remove_member(0)?;
    let menu = roster(draft, &TeamLabels::default(), focus);
    let selected = &menu.items[menu.initial_selected_idx.expect("Undo Removal focus")];
    assert_eq!(selected.name, "Undo Removal");
    let Event::Delegation(action) = &selected.event else {
        panic!("expected a delegation action");
    };
    let Action::UndoRemoval(mut draft) = *action.clone() else {
        panic!("expected Undo Removal");
    };
    assert_eq!(draft.undo_removal()?, 0);
    assert_eq!(draft.team.team.subagents, [second]);
    assert!(draft.undo_removal().is_err());
    Ok(())
}

#[test]
fn ag_chat_and_plan_team_pickers_offer_guided_setup_and_keep_their_back_destination() {
    let config = Delegation::default();
    let labels = TeamLabels::default();
    let mode = ModeKind::Delegation;
    let chat = list(&config, None, TeamList::Chat(mode), &labels, 0, false);
    assert!(
        matches!(&chat.items[1].event, Event::Delegation(action) if matches!(action.as_ref(), Action::PanelSetup(_)))
    );
    assert!(
        matches!(&chat.on_cancel, Some(Event::Delegation(action)) if matches!(action.as_ref(), Action::ReturnToPanel(0)))
    );
    let thread = ThreadId::new();
    let access = CoordinationLevel::Review.suggested();
    let plan = list(
        &config,
        None,
        TeamList::Plan(thread, None, Some(access)),
        &labels,
        0,
        false,
    );
    assert!(
        matches!(&plan.items[1].event, Event::Delegation(action) if matches!(action.as_ref(), Action::PanelSetup(_)))
    );
    assert!(
        matches!(&plan.on_cancel, Some(Event::Delegation(action)) if matches!(action.as_ref(), Action::ReturnToPlanTeams(owner, None, Some(level)) if *owner == thread && *level == access))
    );
}

#[test]
fn ag_team_edits_preserve_permissions_and_the_original_chat() -> color_eyre::Result<()> {
    let access = CoordinationLevel::Review.suggested();
    let mut config = Delegation {
        access,
        ..Default::default()
    };
    let mut draft = Draft {
        team: team(),
        original: None,
        list: TeamList::Settings,
        list_index: 0,
    };
    stage_save(&mut config, &draft)?;
    let saved = config.clone();
    draft.team.subagents.clear();
    assert!(stage_save(&mut config, &draft).is_err());
    assert!(stage_move(&mut config, &draft.team.id, true).is_err());
    assert_eq!(config, saved);
    assert_eq!(config.access, access);
    let first = select_team(
        team(),
        TeamTarget {
            provider: "personal".into(),
            model: "original".into(),
            reasoning_effort: Some(ReasoningEffort::Low),
        },
        None,
    );
    let mut next = team();
    next.id = "another".into();
    let selection = select_team(next, first.team.coordinator.clone(), Some(first.clone()));
    assert_eq!(selection.previous, first.previous);
    assert_eq!(selection.effort, Some(ReasoningEffort::Low));
    assert!(validate_target(&selection.team.coordinator, &[]).is_err());
    Ok(())
}

#[test]
fn ag_deleting_a_team_uses_saved_names_and_clears_only_its_overrides() -> color_eyre::Result<()> {
    let default = team();
    let mut other = default.clone();
    other.id = "other-team".into();
    other.name = "Other Team".into();
    let mut config = Delegation {
        default_team: Some(default.id.clone()),
        teams: vec![default.clone(), other.clone()],
        provider_overrides: BTreeMap::from([
            ("personal".into(), default.id.clone()),
            ("work".into(), other.id.clone()),
        ]),
        ..Default::default()
    };
    let mut draft = Draft {
        team: other.clone(),
        original: Some(other),
        list: TeamList::Settings,
        list_index: 1,
    };
    draft.team.name = "Unsaved Name".into();
    let labels = TeamLabels {
        providers: ProviderNames::from([("work".into(), "Work Gateway".into())]),
        ..Default::default()
    };
    let confirmation = confirm_delete(&config, draft, None, 0, &labels)?;
    assert_eq!(confirmation.title, "Delete Other Team?");
    assert_eq!(
        confirmation.subtitle.as_deref(),
        Some(
            "Deleting Other Team removes it from all accounts. Work Gateway will use the global default, Lead Team."
        )
    );
    assert_eq!(confirmation.initial_selected_idx, Some(1));
    let Event::Delegation(action) = &confirmation.items[0].event else {
        panic!("expected a team action");
    };
    let Action::Delete(_, deletion) = action.as_ref() else {
        panic!("expected a deletion");
    };
    stage_delete(&mut config, deletion)?;
    assert_eq!(config.teams, [default.clone()]);
    assert_eq!(config.default_team, Some(default.id.clone()));
    assert_eq!(
        config.provider_overrides,
        BTreeMap::from([("personal".into(), default.id.clone())])
    );

    let last = prepare_deletion(&config, &default, None)?;
    stage_delete(&mut config, &last)?;
    assert_eq!(config, Delegation::default());
    Ok(())
}
