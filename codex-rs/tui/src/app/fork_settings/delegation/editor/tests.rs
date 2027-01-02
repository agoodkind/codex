use super::*;
use crate::app::test_support::make_test_app;
use crate::app_event::PickerProvider;
use crate::chatwidget::tests::helpers::make_chatwidget_manual_with_sender;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use crossterm::event::KeyCode;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::UnboundedReceiver;

fn next_action(events: &mut UnboundedReceiver<AppEvent>) -> Action {
    std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::ForkSetting(Event::Delegation(action)) => Some(*action),
            _ => None,
        })
        .expect("expected a delegation action")
}

#[tokio::test]
async fn ag_manual_team_can_choose_a_coordinator_and_clear_its_name() -> Result<()> {
    crate::boxed_future!(check_manual_team_editor()).await
}

async fn check_manual_team_editor() -> Result<()> {
    let mut app = crate::boxed_future!(make_test_app()).await;
    let (chat, tx, mut events, _ops) =
        crate::boxed_future!(make_chatwidget_manual_with_sender()).await;
    app.chat_widget = chat;
    app.app_event_tx = tx;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.delegation_editor_action(&mut server, Action::NewTeam(TeamList::Settings))
        .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Choose a Model"), "{popup}");
    app.chat_widget.handle_key_event(KeyCode::Down.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let Action::PickCoordinator(draft) = next_action(&mut events) else {
        panic!("expected the coordinator picker");
    };
    assert!(!draft.team.coordinator.is_configured());

    app.delegation_editor_action(&mut server, Action::PickCoordinator(draft))
        .await?;
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    let Action::Edit(draft, focus) = next_action(&mut events) else {
        panic!("expected Back to restore the editor");
    };
    assert_eq!(focus, 1);
    assert!(!draft.team.coordinator.is_configured());

    let chat_model = app.chat_widget.current_model().to_owned();
    let mut model = app.chat_widget.model_catalog().models()[0].clone();
    model.show_in_picker = true;
    model.multi_agent_version = None;
    model.supported_reasoning_efforts = [ReasoningEffort::Low, ReasoningEffort::High]
        .into_iter()
        .map(
            |effort| codex_protocol::openai_models::ReasoningEffortPreset {
                effort,
                description: String::new(),
            },
        )
        .collect();
    app.delegation_editor_action(&mut server, Action::PickCoordinator(draft))
        .await?;
    let request = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::FetchTeamModelProviders { request_id } => Some(request_id),
            _ => None,
        })
        .expect("expected a team catalog request");
    app.chat_widget.on_picker_providers(
        request,
        ["openai", "work"]
            .into_iter()
            .map(|id| PickerProvider {
                id: id.into(),
                name: id.into(),
                account: None,
            })
            .collect(),
    );
    for provider in ["openai", "work"] {
        app.chat_widget
            .on_picker_models(request, provider.into(), Ok(vec![model.clone()]));
    }
    app.chat_widget.handle_key_event(KeyCode::Down.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let (request, parent, page) = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::OpenProviderPage {
                request_id,
                parent,
                page,
            } => Some((request_id, parent, page)),
            _ => None,
        })
        .expect("expected the selected provider page");
    app.chat_widget.open_provider_page(request, parent, page);
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let choice = next_action(&mut events);
    assert!(matches!(&choice, Action::EditCoordinator(_, target, 0)
        if target.provider == "work" && target.model == model.model && target.reasoning_effort.is_none()));
    app.delegation_editor_action(&mut server, choice).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(
        popup.contains("Reasoning Effort") && popup.contains("Model Default"),
        "{popup}"
    );
    assert!(popup.contains("Save Coordinator"), "{popup}");
    app.chat_widget.handle_key_event(KeyCode::End.into());
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let Action::SaveCoordinator(mut draft) = next_action(&mut events) else {
        panic!("expected Save Coordinator");
    };
    assert_eq!(draft.team.coordinator.provider, "work");
    assert_eq!(draft.team.coordinator.model, model.model);
    assert_eq!(app.chat_widget.current_model(), chat_model);

    app.delegation_editor_action(
        &mut server,
        Action::AddMember(RosterDraft::new(draft.clone())),
    )
    .await?;
    let request = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(|event| match event {
            AppEvent::FetchTeamModelProviders { request_id } => Some(request_id),
            _ => None,
        })
        .expect("expected a subagent catalog request");
    app.chat_widget.on_picker_providers(
        request,
        vec![PickerProvider {
            id: "work".into(),
            name: "Work".into(),
            account: None,
        }],
    );
    app.chat_widget
        .on_picker_models(request, "work".into(), Ok(vec![model]));
    roster_keys(&mut app, &mut server, &mut events, [KeyCode::Enter]).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    for label in ["Add Subagent", "Model Default", "Balanced", "Save Subagent"] {
        assert!(popup.contains(label), "{popup}");
    }
    assert!(!popup.contains("Remove Subagent"));
    roster_keys(
        &mut app,
        &mut server,
        &mut events,
        [KeyCode::Down, KeyCode::Down, KeyCode::Enter],
    )
    .await?;
    roster_keys(
        &mut app,
        &mut server,
        &mut events,
        [KeyCode::Down, KeyCode::Enter],
    )
    .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(
        popup.contains("Save Subagent") && popup.contains("Deep"),
        "{popup}"
    );
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    let Action::Roster(roster, 0) = next_action(&mut events) else {
        panic!("expected Back to return to the subagent list");
    };
    assert!(roster.team.team.subagents.is_empty());

    draft.team.name = "Review".into();
    app.delegation_editor_action(&mut server, Action::Edit(draft, 0))
        .await?;
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let name = next_action(&mut events);
    assert!(matches!(&name, Action::Name(_)));
    app.delegation_editor_action(&mut server, name).await?;
    for _ in "Review".chars() {
        app.chat_widget.handle_key_event(KeyCode::Backspace.into());
    }
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let named = next_action(&mut events);
    assert!(matches!(&named, Action::Named(_, name) if name.is_empty()));
    app.delegation_editor_action(&mut server, named).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Add a Name"), "{popup}");
    Ok(())
}

#[tokio::test]
async fn ag_subagent_edits_and_undo_remain_in_the_draft_until_save_team() -> Result<()> {
    crate::boxed_future!(check_subagent_roster()).await
}

async fn check_subagent_roster() -> Result<()> {
    use KeyCode::Down;
    use KeyCode::Enter;
    use KeyCode::Esc;

    let mut app = crate::boxed_future!(make_test_app()).await;
    let (chat, tx, mut events, _ops) =
        crate::boxed_future!(make_chatwidget_manual_with_sender()).await;
    app.chat_widget = chat;
    app.app_event_tx = tx;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());

    let coordinator = TeamTarget {
        provider: "openai".into(),
        model: "coordinator-model".into(),
        reasoning_effort: None,
    };
    let member = Member {
        id: "worker".into(),
        target: TeamTarget {
            model: "worker-model".into(),
            ..coordinator.clone()
        },
        capability: Capability::Speed,
    };
    let mut team = Team {
        id: "roster-test".into(),
        name: "Development".into(),
        coordinator,
        subagents: vec![member],
    };
    let draft = Draft {
        team: team.clone(),
        original: None,
        list: TeamList::Settings,
        list_index: 0,
    };
    app.delegation_editor_action(&mut server, Action::Edit(draft, ui::ROSTER_ROW))
        .await?;

    roster_keys(&mut app, &mut server, &mut events, [Enter]).await?;
    roster_keys(&mut app, &mut server, &mut events, [Enter]).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Reasoning Effort"), "{popup}");
    roster_keys(&mut app, &mut server, &mut events, [Down, Down, Enter]).await?;
    roster_keys(&mut app, &mut server, &mut events, [Down, Enter]).await?;

    roster_keys(&mut app, &mut server, &mut events, [Down, Down, Enter]).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Save Team"), "{popup}");
    roster_keys(&mut app, &mut server, &mut events, [Enter]).await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Balanced"), "{popup}");
    roster_keys(&mut app, &mut server, &mut events, [Enter]).await?;
    roster_keys(
        &mut app,
        &mut server,
        &mut events,
        [Down, Down, Down, Enter],
    )
    .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Undo Removal"), "{popup}");
    roster_keys(&mut app, &mut server, &mut events, [Enter]).await?;
    roster_keys(&mut app, &mut server, &mut events, [Esc]).await?;

    assert!(
        app.load_local_settings()
            .await?
            .0
            .delegation
            .teams
            .is_empty()
    );
    roster_keys(&mut app, &mut server, &mut events, [Down, Enter]).await?;
    team.subagents[0].capability = Capability::Balanced;
    assert_eq!(app.load_local_settings().await?.0.delegation.teams, [team]);
    Ok(())
}

async fn roster_keys(
    app: &mut App,
    server: &mut AppServerSession,
    events: &mut UnboundedReceiver<AppEvent>,
    keys: impl IntoIterator<Item = KeyCode>,
) -> Result<()> {
    for key in keys {
        app.chat_widget.handle_key_event(key.into());
    }
    app.delegation_editor_action(server, next_action(events))
        .await
}
