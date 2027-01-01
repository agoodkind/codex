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
    let menu = list(&config, Some(&team), TeamList::Chat(mode), &labels, 0);
    let row = &menu.items[0];
    assert_eq!(row.name, "Lead Team (Global Default)");
    assert!(row.is_current);
    assert_eq!(
        row.description.as_deref(),
        Some(
            "Coordinator: OpenAI / Lead Model (High)\nSpeed: OpenAI / Lead Model (High)\nSpeed: Work Gateway / helper (Model Default)"
        )
    );
    assert!(
        matches!(&row.event, Event::Delegation(action) if matches!(action.as_ref(), Action::Apply(selected_mode, selected) if *selected_mode == mode && selected == &team))
    );
    let member = team.subagents[0].clone();
    let picker = capabilities(
        MemberDraft {
            team: Draft {
                team,
                original: None,
                list: TeamList::Settings,
                list_index: 0,
            },
            index: 0,
            member,
        },
        &labels,
    );
    assert_eq!(
        picker
            .subtitle
            .as_deref()
            .and_then(|text| text.lines().next()),
        Some("OpenAI / Lead Model (High)")
    );
}

#[test]
fn ag_empty_team_preferences_open_the_editor_with_their_own_return_destination() {
    let config = Delegation::default();
    let labels = TeamLabels::default();
    let teams = list(&config, None, TeamList::Settings, &labels, 0);
    let help = teams.subtitle.expect("empty team guidance");
    for capability in Capability::ALL {
        assert!(help.contains(capability.description()));
    }
    let global = choose_preference(&config, None, &labels);
    let overrides = provider_overrides(&config, &labels.providers, 0);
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
    let providers = ProviderNames::from([("openai".into(), "OpenAI".into())]);
    let view = provider_overrides(&config, &providers, 0);
    assert_eq!(
        view.items[0].description.as_deref(),
        Some("Global Default (Lead Team)")
    );
    assert!(
        view.subtitle
            .expect("override guidance")
            .contains("before entering Delegation")
    );
}

#[test]
fn ag_plan_requires_access_confirmation_before_enabling_implementation() {
    let thread = ThreadId::new();
    let team = team();
    let incomplete = plan(thread, Some(team.clone()), None, 0);
    assert_eq!(
        incomplete.items[2].disabled_reason.as_deref(),
        Some("Confirm a coordination level.")
    );
    assert!(
        matches!(&incomplete.on_cancel, Some(Event::Delegation(action)) if matches!(action.as_ref(), Action::ReopenPlan(owner) if *owner == thread))
    );
    assert!(
        matches!(&incomplete.items[1].event, Event::Delegation(action) if matches!(action.as_ref(), Action::ChoosePlanAccess(owner, Some(selected), None) if *owner == thread && selected == &team))
    );
    let access = CoordinationLevel::Review.suggested();
    let complete = plan(thread, Some(team.clone()), Some(access), 1);
    assert!(
        matches!(&complete.items[2].event, Event::Delegation(action) if matches!(action.as_ref(), Action::LaunchPlan(owner, selected, confirmed_access) if *owner == thread && selected == &team && *confirmed_access == access))
    );
    assert_eq!(complete.items[2].name, "Implement Plan");
    assert!(complete.items[2].disabled_reason.is_none());
    assert_eq!(
        plan(thread, None, Some(access), 1).items[2]
            .disabled_reason
            .as_deref(),
        Some("Choose an agent team.")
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
