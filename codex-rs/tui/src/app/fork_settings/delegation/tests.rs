use super::*;
use crate::app::test_support::make_test_app;
use crate::app::tests::make_test_app_with_channels;
use crate::app::tests::test_thread_session;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::stage_save;
use crossterm::event::KeyCode;
use pretty_assertions::assert_eq;

fn draft(id: &str, name: &str, provider: &str) -> Draft {
    let target = TeamTarget {
        provider: provider.into(),
        model: "coordinator".into(),
        reasoning_effort: Some(ReasoningEffort::High),
    };
    Draft {
        team: Team {
            id: id.into(),
            name: name.into(),
            coordinator: target,
            subagents: vec![
                Member {
                    id: "first".into(),
                    capability: Capability::Speed,
                    target: TeamTarget {
                        provider: "other.account".into(),
                        model: "worker".into(),
                        reasoning_effort: Some(ReasoningEffort::Low),
                    },
                },
                Member {
                    id: "second".into(),
                    capability: Capability::Speed,
                    target: TeamTarget {
                        provider: "other.account".into(),
                        model: "worker".into(),
                        reasoning_effort: Some(ReasoningEffort::Medium),
                    },
                },
            ],
        },
        original: None,
        list: TeamList::Settings,
        list_index: 0,
    }
}

#[tokio::test]
async fn ag_delegation_entry_routes_share_the_panel_and_restore_their_parent() -> Result<()> {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;

    let mut app = Box::pin(make_test_app()).await;
    let (client, _commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Embedded,
    );
    app.configure_test_thread_quiet(ThreadId::new());
    let mut mode = app.chat_widget.effective_collaboration_mode();
    mode.mode = ModeKind::Plan;
    app.chat_widget.set_effective_collaboration_mode(mode);
    let provider = app.chat_widget.config_ref().model_provider_id.clone();
    let team = draft("first", "Development", &provider);
    stage_save(&mut app.local_settings.delegation, &team)?;

    Box::pin(app.delegation_action(&mut server, Action::Panel)).await?;
    let chat_panel = render_bottom_popup(&app.chat_widget, 140);
    for label in [
        "This chat stays in Plan mode",
        "This Chat",
        "Enter Delegation Mode",
        "All Chats",
        "Manage Teams",
        "Global Default",
        "Provider Overrides",
        "Default Level",
    ] {
        assert!(chat_panel.contains(label), "{chat_panel}");
    }
    let lines = chat_panel.lines().collect::<Vec<_>>();
    for section in ["This Chat", "All Chats"] {
        let index = lines
            .iter()
            .position(|line| line.contains(section))
            .expect("section heading");
        assert!(lines[index - 1].trim().is_empty(), "{chat_panel}");
        assert!(lines[index].contains("Current Value"), "{chat_panel}");
        assert!(lines[index].contains("Description"), "{chat_panel}");
    }
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    Box::pin(app.delegation_action(&mut server, Action::PanelCancel)).await?;
    assert!(!app.chat_widget.has_active_view());

    app.chat_widget.open_config_panel();
    let config_panel = render_bottom_popup(&app.chat_widget, 140);
    Box::pin(app.handle_fork_setting(&mut server, codex_settings::Event::Open(Page::Subagent)))
        .await;
    assert_eq!(render_bottom_popup(&app.chat_widget, 140), chat_panel);
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    Box::pin(app.delegation_action(&mut server, Action::PanelCancel)).await?;
    assert_eq!(render_bottom_popup(&app.chat_widget, 140), config_panel);

    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    app.chat_widget.open_model_command_popup();
    let model_picker = render_bottom_popup(&app.chat_widget, 140);
    app.chat_widget.handle_key_event(KeyCode::End.into());
    let last_page = render_bottom_popup(&app.chat_widget, 140);
    assert!(last_page.contains("Enter Delegation Mode"), "{last_page}");
    app.chat_widget.dismiss_provider_view("model-selection");
    Box::pin(app.delegation_action(&mut server, Action::PanelFromModel)).await?;
    assert_eq!(render_bottom_popup(&app.chat_widget, 140), chat_panel);
    app.chat_widget.handle_key_event(KeyCode::Esc.into());
    Box::pin(app.delegation_action(&mut server, Action::PanelCancel)).await?;
    assert_eq!(render_bottom_popup(&app.chat_widget, 140), model_picker);
    Ok(())
}

#[tokio::test]
async fn ag_team_validation_uses_the_server_catalog_for_a_local_daemon() -> Result<()> {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_client::CloudOperation;
    use codex_app_server_protocol::ClientRequest;
    use serde_json::json;

    let (client, mut commands, _events) = CloudClient::channel(1);
    let server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Embedded,
    );
    let mut team = draft("legacy", "Neon", "gemini").team;
    for member in &mut team.subagents {
        member.target = team.coordinator.clone();
    }
    for available in [true, false] {
        let reply = async {
            let command = commands.recv().await.expect("model catalog request");
            let CloudOperation::Request(request) = command.operation else {
                panic!("expected a request");
            };
            let ClientRequest::ModelList { params, .. } = *request else {
                panic!("expected model/list");
            };
            assert_eq!(params.model_provider.as_deref(), Some("gemini"));
            let response = if available {
                Ok(Ok(json!({"data": [{
                    "id": "coordinator", "model": "coordinator", "displayName": "Neon",
                    "description": "", "hidden": false, "isDefault": true,
                    "defaultReasoningEffort": "high", "supportedReasoningEfforts": []
                }], "nextCursor": null})))
            } else {
                Err(std::io::Error::other("provider unavailable"))
            };
            command.response.send(response).unwrap();
        };
        let (result, ()) = tokio::join!(App::validate_team_models(&server, &team), reply);
        if available {
            let (effort, catalogs) = result?;
            assert_eq!(effort, Some(ReasoningEffort::High));
            assert_eq!(catalogs.len(), 1);
        } else {
            assert!(result.is_err());
        }
    }
    Ok(())
}

#[tokio::test]
async fn ag_plan_delegation_waits_for_an_explicit_level() {
    let mut app = Box::pin(make_test_app()).await;
    let team = draft("first", "Everyday", "openai").team;
    let plan = ui::plan::Plan::new(ThreadId::new(), Some(team), None, &Default::default());
    app.chat_widget
        .show_selection_view(crate::bottom_pane::plan_view(plan, 0));
    let popup = render_bottom_popup(&app.chat_widget, 110);
    for label in [
        "Everyday",
        "Coordinator",
        "Subagents",
        "other.account / worker (Low)",
        "other.account / worker (Medium)",
        "Verify and Review Only",
        "Share the Work Equally",
        "Choose a delegation level first.",
    ] {
        assert!(popup.contains(label), "{popup}");
    }
    assert!(!popup.contains("Coordinator’s Role"));
    for key in [KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
        app.chat_widget.handle_key_event(key.into());
    }
    let popup = render_bottom_popup(&app.chat_widget, 110);
    for label in [
        "(x) Verify and Review Only",
        "[x] Inspect Files",
        "[ ] Search the Web",
        "[ Implement Plan ]  [ Back ]",
    ] {
        assert!(popup.contains(label), "{popup}");
    }
    assert!(!popup.contains("Choose a delegation level first."));
}

#[tokio::test]
async fn ag_empty_team_menu_explains_when_the_first_team_becomes_default() {
    let mut app = Box::pin(make_test_app()).await;
    let menu = ui::list(
        &Delegation::default(),
        None,
        TeamList::Settings,
        &ui::TeamLabels::default(),
        0,
        false,
    );
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    for width in [60, 106] {
        let popup = render_bottom_popup(&app.chat_widget, width);
        assert!(
            popup
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("The first team becomes the global default for Delegation."),
            "{popup}"
        );
        assert!(
            popup.contains("New Team") && popup.contains("Back"),
            "{popup}"
        );
    }
}

#[tokio::test]
async fn ag_manage_teams_shows_each_team_with_its_default_and_models() {
    let mut app = Box::pin(make_test_app()).await;
    let team = draft("first", "First Team", "openai").team;
    let config = Delegation {
        default_team: Some(team.id.clone()),
        teams: vec![team],
        ..Default::default()
    };
    let labels = ui::TeamLabels {
        providers: ui::ProviderNames::from([
            ("openai".into(), "OpenAI".into()),
            ("other.account".into(), "Other Provider".into()),
        ]),
        models: BTreeMap::from([(
            "other.account".into(),
            BTreeMap::from([("worker".into(), "Worker Model".into())]),
        )]),
    };
    let menu = ui::list(&config, None, TeamList::Settings, &labels, 0, false);
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    let popup = render_bottom_popup(&app.chat_widget, 120);
    let row = popup
        .lines()
        .find(|line| line.contains("First Team"))
        .expect("team row");
    assert!(row.contains("Global Default"), "{popup}");
    assert!(
        row.contains("coordinator / Worker Model, Worker Model"),
        "{popup}"
    );
}

#[tokio::test]
async fn ag_switch_teams_discloses_the_selected_provider_above_the_options() {
    let mut app = Box::pin(make_test_app()).await;
    let provider = app.chat_widget.config_ref().model_provider_id.clone();
    let current = draft("first", "Development", &provider).team;
    let replacement = draft("second", "Review", "review.account").team;
    let config = Delegation {
        teams: vec![current.clone(), replacement],
        ..Default::default()
    };
    let labels = ui::TeamLabels {
        providers: ui::ProviderNames::from([("review.account".into(), "Work Account".into())]),
        ..Default::default()
    };
    let view = ui::list(
        &config,
        Some(&current),
        TeamList::Chat(ModeKind::Delegation),
        &labels,
        0,
        true,
    );
    app.show_switch_teams(view, &config.teams, &labels);
    app.chat_widget.handle_key_event(KeyCode::Down.into());
    let popup = render_bottom_popup(&app.chat_widget, 140);
    let disclosure = popup
        .find("Switching to Review shares this chat’s history with Work Account.")
        .expect("provider disclosure");
    let row = popup.find("› Review").expect("unnumbered selected team");
    assert!(disclosure < row, "{popup}");
    app.chat_widget.handle_key_event(KeyCode::Up.into());
    let popup = render_bottom_popup(&app.chat_widget, 140);
    assert!(
        popup.contains("Switching providers shares this chat’s history."),
        "{popup}"
    );
}

#[tokio::test]
async fn ag_agent_teams_save_and_replace_referenced_global_default() -> Result<()> {
    let mut app = Box::pin(make_test_app()).await;
    let mut server = Box::pin(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let mut config = Delegation::default();
    let first = draft("first", "First Team", "openai");
    let second = draft("second", "Second Team", "work.account");
    stage_save(&mut config, &first)?;
    stage_save(&mut config, &second)?;
    config.teams.swap(0, 1);
    config
        .provider_overrides
        .insert("work.account".into(), first.team.id.clone());
    config
        .provider_overrides
        .insert("openai".into(), second.team.id.clone());
    app.save_team_preferences(&mut server, config.clone())
        .await?;
    Box::pin(app.delegation_action(&mut server, Action::Panel)).await?;
    let access = CoordinationLevel::Review.suggested();
    app.save_delegation_access(&mut server, access).await?;
    assert_eq!(
        app.chat_widget
            .fork
            .delegation_panel
            .as_ref()
            .map(|panel| panel.access),
        Some(access)
    );
    app.chat_widget.dismiss_provider_view("delegation-panel");
    Box::pin(app.delegation_action(&mut server, Action::PanelCancel)).await?;
    let (reopened, _) = app.load_local_settings().await?;
    let mut config = reopened.delegation;
    assert_eq!(config.access, access);
    assert_eq!(config.teams, [second.team.clone(), first.team.clone()]);
    assert_eq!(config.default_team.as_deref(), Some("first"));
    assert_eq!(
        config
            .preferred_team("work.account")
            .map_err(|error| eyre!(error))?,
        Some(first.team.clone())
    );
    assert_eq!(
        config
            .preferred_team("openai")
            .map_err(|error| eyre!(error))?,
        Some(second.team.clone())
    );

    let mut deleting = first.clone();
    deleting.original = Some(first.team);
    let replacements = ui::confirm_delete(
        &config,
        deleting.clone(),
        None,
        0,
        &ui::TeamLabels::default(),
    )?;
    let choose_replacement = menu_action(&replacements, 0);
    assert!(matches!(choose_replacement, Action::ConfirmReplacement(..)));
    app.delegation_action(&mut server, choose_replacement)
        .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Delete First Team?"), "{popup}");
    assert!(
        popup.contains("Second Team will become the global default."),
        "{popup}"
    );
    assert!(
        popup
            .lines()
            .any(|line| line.contains("›") && line.contains("Back")),
        "{popup}"
    );
    assert_eq!(app.load_local_settings().await?.0.delegation, config);

    let confirmation = ui::confirm_delete(
        &config,
        deleting.clone(),
        Some("second"),
        0,
        &ui::TeamLabels::default(),
    )?;
    let back = menu_action(
        &confirmation,
        confirmation
            .initial_selected_idx
            .expect("initial selection"),
    );
    assert!(matches!(back, Action::ConfirmDelete(_)));
    app.delegation_action(&mut server, back).await?;
    assert_eq!(app.load_local_settings().await?.0.delegation, config);

    let stale_delete = menu_action(&confirmation, 0);
    config
        .provider_overrides
        .insert("new.account".into(), "first".into());
    app.save_team_preferences(&mut server, config.clone())
        .await?;
    app.delegation_action(&mut server, stale_delete).await?;
    assert_eq!(app.load_local_settings().await?.0.delegation, config);

    let confirmation = ui::confirm_delete(
        &config,
        deleting,
        Some("second"),
        0,
        &ui::TeamLabels::default(),
    )?;
    app.delegation_action(&mut server, menu_action(&confirmation, 0))
        .await?;
    let config = app.load_local_settings().await?.0.delegation;
    assert_eq!(config.teams, [second.team]);
    assert_eq!(config.default_team.as_deref(), Some("second"));
    assert_eq!(
        config.provider_overrides,
        BTreeMap::from([("openai".into(), "second".into())])
    );

    let override_menu =
        ui::choose_preference(&config, Some(("openai", 0)), &ui::TeamLabels::default());
    assert_eq!(override_menu.items[0].name, "Use Global Default");
    assert_eq!(override_menu.items[0].value.as_deref(), Some("Second Team"));
    assert!(!override_menu.items[0].is_current);
    app.delegation_action(&mut server, menu_action(&override_menu, 0))
        .await?;
    let inherited = app.load_local_settings().await?.0.delegation;
    assert_eq!(inherited.default_team.as_deref(), Some("second"));
    assert!(inherited.provider_overrides.is_empty());
    Ok(())
}

#[tokio::test]
async fn ag_panel_edits_wait_for_activation_and_cancel_preserves_the_draft() -> Result<()> {
    let mut app = Box::pin(make_test_app()).await;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let team = draft("first", "Development", "openai").team;
    app.local_settings.delegation.teams.push(team);
    let mode = app.chat_widget.active_mode_kind();
    app.chat_widget.insert_str("Keep this draft");
    for action in [
        Action::Panel,
        Action::PickPanelLevel(CoordinationLevel::Review),
        Action::PanelTools,
        Action::ToolsToggle(1, true),
        Action::ToolsBack,
    ] {
        Box::pin(app.delegation_action(&mut server, action)).await?;
        assert_eq!(app.chat_widget.active_mode_kind(), mode);
    }
    let menu = render_bottom_popup(&app.chat_widget, 140);
    assert!(menu.contains("Development"), "{menu}");
    assert!(menu.contains("Verify and Review"), "{menu}");
    assert!(menu.contains("Search the Web"), "{menu}");
    Box::pin(app.delegation_action(&mut server, Action::PanelCancel)).await?;
    assert!(app.chat_widget.inherits_delegation());
    assert!(!app.local_settings.delegation.access.web);
    assert_eq!(
        app.chat_widget.composer_draft_snapshot().text,
        "Keep this draft"
    );
    Ok(())
}

#[tokio::test]
async fn ag_config_activation_and_active_team_switch_preserve_the_draft() -> Result<()> {
    crate::boxed_future!(check_activation_and_switch()).await
}

async fn check_activation_and_switch() -> Result<()> {
    use codex_app_server_client::AppServerClient;
    use codex_app_server_client::CloudClient;
    use codex_app_server_client::CloudOperation;
    use codex_app_server_protocol::ClientRequest;
    use serde_json::json;

    let (mut app, mut events, _ops) = make_test_app_with_channels().await;
    let (client, mut commands, _events) = CloudClient::channel(1);
    let mut server = AppServerSession::new(
        crate::backend_id::BackendId::new(),
        AppServerClient::Cloud(client),
        crate::ThreadParamsMode::Embedded,
    );
    app.bind_test_backend(server.backend_id());
    let thread_id = ThreadId::new();
    let session = test_thread_session(thread_id, app.config.cwd.to_path_buf());
    app.enqueue_primary_thread_session(session, Vec::new())
        .await?;
    let provider = app.chat_widget.config_ref().model_provider_id.clone();
    let mut config = Delegation::default();
    let teams = [("develop", "Development"), ("review", "Review")].map(|(id, name)| {
        let mut draft = draft(id, name, &provider);
        for member in &mut draft.team.subagents {
            member.target = draft.team.coordinator.clone();
        }
        stage_save(&mut config, &draft).expect("valid team")
    });
    app.local_settings.delegation = config;
    app.chat_widget.insert_str("Keep this draft");
    app.chat_widget.open_config_panel();
    app.open_delegation();
    app.chat_widget.handle_key_event(KeyCode::Enter.into());
    let activation = std::iter::from_fn(|| events.try_recv().ok())
        .find_map(delegation_event)
        .expect("activate from shared panel");
    assert!(matches!(activation, Action::PanelActivate));

    for (index, team) in teams.into_iter().enumerate() {
        let action = if index == 0 {
            activation.clone()
        } else {
            let mode = app.chat_widget.active_mode_kind();
            let menu = ui::list(
                &app.local_settings.delegation,
                app.active_team_selection().map(|selection| &selection.team),
                TeamList::Chat(mode),
                &app.team_labels(),
                index,
                true,
            );
            menu_action(&menu, index)
        };
        let replies = async {
            let command = commands.recv().await.expect("model catalog request");
            let CloudOperation::Request(request) = command.operation else {
                panic!("expected a request");
            };
            let ClientRequest::ModelList { params, .. } = *request else {
                panic!("expected model/list");
            };
            assert_eq!(params.model_provider.as_deref(), Some(provider.as_str()));
            command
                .response
                .send(Ok(Ok(json!({"data": [{
                    "id": "coordinator", "model": "coordinator", "displayName": "Coordinator",
                    "description": "", "hidden": false, "isDefault": true,
                    "defaultReasoningEffort": "high", "supportedReasoningEfforts": []
                }], "nextCursor": null}))))
                .unwrap();
            let command = commands.recv().await.expect("thread settings request");
            let CloudOperation::Request(request) = command.operation else {
                panic!("expected a request");
            };
            let ClientRequest::ThreadSettingsUpdate { params, .. } = *request else {
                panic!("expected thread/settings/update");
            };
            assert_eq!(params.thread_id, thread_id.to_string());
            assert_eq!(
                params
                    .collaboration_mode
                    .expect("Delegation mode")
                    .mode
                    .pair_key(),
                Some(team.key())
            );
            command.response.send(Ok(Ok(json!({})))).unwrap();
        };
        let apply = async {
            app.delegation_action(&mut server, action)
                .await
                .expect("select the team");
            assert_eq!(
                app.active_team_selection().map(|selection| &selection.team),
                Some(&team)
            );
        };
        tokio::join!(apply, replies);
        assert_eq!(
            app.chat_widget.composer_draft_snapshot().text,
            "Keep this draft"
        );
        let popup = render_bottom_popup(&app.chat_widget, 140);
        assert!(!popup.contains("Configuration"), "{popup}");
        if index == 0 {
            assert!(!app.chat_widget.has_active_view());
            app.delegation_action(&mut server, Action::Panel).await?;
            app.local_settings.delegation.teams[0].name = "Edited Development".into();
            app.refresh_panel_team()?;
            assert_eq!(
                app.active_team_selection().map(|selection| &selection.team),
                Some(&team)
            );
            assert_eq!(
                app.chat_widget
                    .fork
                    .delegation_panel
                    .as_ref()
                    .and_then(|panel| panel.team.as_ref()),
                Some(&team)
            );
            app.chat_widget.dismiss_provider_view("delegation-panel");
        } else {
            assert!(popup.contains("coordinates Review"), "{popup}");
        }
    }
    Ok(())
}

fn delegation_event(event: crate::app_event::AppEvent) -> Option<Action> {
    use crate::app_event::AppEvent;

    match event {
        AppEvent::ForkSetting(codex_settings::Event::Delegation(action)) => Some(*action),
        AppEvent::ThreadViewEvent { event, .. } => delegation_event(*event),
        _ => None,
    }
}

fn menu_action(menu: &codex_settings::Menu, index: usize) -> Action {
    let codex_settings::Event::Delegation(action) = &menu.items[index].event else {
        panic!("expected a team action")
    };
    action.as_ref().clone()
}
