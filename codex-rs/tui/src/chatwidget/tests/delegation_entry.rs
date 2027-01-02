use super::*;
use crate::app_event::PickerProvider;
use codex_config::config_toml::delegation::Selection;
use codex_config::config_toml::delegation::StartupMode;
use codex_config::config_toml::delegation::Target;
use codex_config::config_toml::delegation::Team;
use codex_config::config_toml::delegation::TeamTarget;
use codex_settings::subagent::Action;

fn delegation_panel_origin(event: AppEvent) -> Option<bool> {
    match event {
        AppEvent::ScopedModelPicker { event, .. } => delegation_panel_origin(*event),
        AppEvent::ForkSetting(codex_settings::Event::Delegation(action)) => match *action {
            Action::Panel => Some(false),
            Action::PanelFromModel => Some(true),
            _ => None,
        },
        _ => None,
    }
}

#[tokio::test]
async fn ag_delegation_command_opens_chat_panel() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.bottom_pane
        .set_composer_text("/delegation".into(), Vec::new(), Vec::new());
    chat.handle_key_event(KeyCode::Enter.into());

    let origin = std::iter::from_fn(|| events.try_recv().ok()).find_map(delegation_panel_origin);
    assert_eq!(origin, Some(false));
    assert!("coordination".parse::<SlashCommand>().is_err());
}

#[tokio::test]
async fn ag_preferred_startup_delegation_skips_an_empty_team_list() {
    let (mut chat, mut events, mut ops) = make_chatwidget_manual(None).await;
    chat.local_settings.tui.startup_mode = StartupMode::Delegation;
    chat.initial_user_message = Some("Keep this prompt".into());
    chat.handle_thread_session(super::app_server::configured_thread_session(ThreadId::new()));

    assert_matches!(
        next_submit_op(&mut ops),
        Op::UserTurn {
            collaboration_mode: Some(CollaborationMode {
                mode: ModeKind::Default,
                ..
            }),
            ..
        }
    );
    assert!(
        !std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(
            event,
            AppEvent::ForkSetting(codex_settings::Event::Delegation(action))
                if matches!(*action, Action::Switch(_))
        ))
    );
}

#[tokio::test]
async fn ag_standalone_model_picker_keeps_delegation_selected_after_model_refresh() {
    for kind in [ModeKind::Default, ModeKind::Plan] {
        let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
        chat.thread_id = Some(ThreadId::new());
        let mut mode = chat.effective_collaboration_mode();
        mode.mode = kind;
        chat.set_effective_collaboration_mode(mode);
        let mut preset = get_available_model(&chat, "gpt-5.5");
        chat.model_catalog = Arc::new(ModelCatalog::new(vec![preset.clone()], None));

        chat.dispatch_command(SlashCommand::Model);
        assert!(render_bottom_popup(&chat, 120).contains("Enter Delegation Mode"));
        chat.handle_key_event(KeyCode::Down.into());
        let request = chat
            .model_popup_request_id
            .expect("/model should fetch models");
        preset.description = "Refreshed description".into();
        assert!(chat.on_models_loaded(request, Ok(vec![preset])));
        chat.handle_key_event(KeyCode::Enter.into());

        let origin =
            std::iter::from_fn(|| events.try_recv().ok()).find_map(delegation_panel_origin);
        assert_eq!(origin, Some(true));
    }
}

#[tokio::test]
async fn ag_provider_picker_keeps_delegation_searchable_after_provider_refresh() {
    let (mut chat, mut events, _ops) = make_chatwidget_manual(Some("gpt-5.5")).await;
    chat.thread_id = Some(ThreadId::new());
    let preset = get_available_model(&chat, "gpt-5.5");
    chat.model_catalog = Arc::new(ModelCatalog::new(
        vec![preset.clone()],
        Some("openai".into()),
    ));
    chat.dispatch_command(SlashCommand::Model);
    let request = chat
        .model_popup_request_id
        .expect("/model should fetch models");
    chat.handle_key_event(KeyCode::Down.into());
    chat.on_picker_providers(
        request,
        [("openai", "OpenAI"), ("work", "Work")]
            .into_iter()
            .map(|(id, name)| PickerProvider {
                id: id.into(),
                name: name.into(),
                account: None,
            })
            .collect(),
    );
    let popup = render_bottom_popup(&chat, 120);
    assert!(popup.contains("Enter Delegation Mode"), "{popup}");
    assert_eq!(
        chat.bottom_pane
            .selected_index_for_present_view(super::super::model_popups::MODEL_SELECTION_VIEW_ID,),
        Some(2),
    );
    for character in "Enter Delegation Mode".chars() {
        chat.handle_key_event(KeyCode::Char(character).into());
    }
    chat.on_picker_models(request, "work".into(), Ok(vec![preset]));
    chat.handle_key_event(KeyCode::Enter.into());

    let origin = std::iter::from_fn(|| events.try_recv().ok()).find_map(delegation_panel_origin);
    assert_eq!(origin, Some(true));

    chat.open_model_popup();
    assert!(!render_bottom_popup(&chat, 120).contains("Enter Delegation Mode"));
}

#[tokio::test]
async fn ag_delegation_footer_displays_the_active_team_without_the_coordination_level() {
    let (mut chat, _events, _ops) = make_chatwidget_manual(None).await;
    chat.thread_id = Some(ThreadId::new());
    chat.config.ephemeral = true;
    let team = Team {
        id: "team".into(),
        name: "Myteam".into(),
        coordinator: TeamTarget::default(),
        subagents: Vec::new(),
    };
    let mut mode = chat.effective_collaboration_mode();
    mode.mode = ModeKind::DelegationWeb.with_pair(Some(team.key()));
    chat.set_effective_collaboration_mode(mode);
    let mut selection = Selection {
        team,
        previous: Target {
            provider: "openai".into(),
            model: "gpt-5.5".into(),
        },
        effort: None,
    };
    chat.remember_pair(Some(selection.clone()));
    let footer = render_bottom_popup(&chat, 120);
    assert!(
        footer.contains("Delegation (Myteam) (⇧tab to cycle)"),
        "{footer}"
    );

    selection.team.name.clear();
    chat.remember_pair(Some(selection));
    let footer = render_bottom_popup(&chat, 120);
    assert!(footer.contains("Delegation (⇧tab to cycle)"), "{footer}");
}
