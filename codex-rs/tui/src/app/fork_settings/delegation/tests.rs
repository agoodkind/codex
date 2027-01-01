use super::*;
use crate::app::test_support::make_test_app;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::stage_save;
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
async fn ag_delegation_settings_show_selected_help_below_rows_on_narrow_screens() {
    let mut app = Box::pin(make_test_app()).await;
    app.open_delegation();

    let narrow = render_bottom_popup(&app.chat_widget, 60);
    let back = narrow.find("Back").expect("Back row");
    let help = narrow
        .find("Create and manage teams of agents.")
        .expect("Agent Teams description");
    assert!(help > back, "{narrow}");
    assert!(
        !narrow.contains("Choose which team Codex uses by default."),
        "{narrow}"
    );

    app.chat_widget
        .handle_key_event(crossterm::event::KeyCode::Down.into());
    let narrow = render_bottom_popup(&app.chat_widget, 60);
    let back = narrow.find("Back").expect("Back row");
    let help = narrow
        .find("Choose which team Codex uses by default.")
        .expect("Global Default description");
    assert!(help > back, "{narrow}");
    assert!(
        !narrow.contains("Create and manage teams of agents."),
        "{narrow}"
    );

    let wide = render_bottom_popup(&app.chat_widget, 106);
    assert!(
        wide.lines().any(|line| line.contains("Agent Teams")
            && line.contains("0 saved teams")
            && line.contains("Create and manage teams of agents.")),
        "{wide}"
    );
    assert!(
        wide.lines().any(|line| line.contains("Global Default")
            && line.contains("Not Set")
            && line.contains("Choose which team Codex uses by default.")),
        "{wide}"
    );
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
    let menu = ui::plan(ThreadId::new(), Some(team), None, 0);
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Choose a Level"), "{popup}");
    assert!(
        popup.contains("Confirm a coordination level first."),
        "{popup}"
    );
    assert!(
        popup.contains("Work begins when you select Implement Plan."),
        "{popup}"
    );
    app.chat_widget
        .handle_key_event(crossterm::event::KeyCode::Down.into());
    app.chat_widget
        .handle_key_event(crossterm::event::KeyCode::Down.into());
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(
        popup
            .lines()
            .any(|line| line.contains("›") && line.contains("Back")),
        "{popup}"
    );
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
    );
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    for width in [60, 106] {
        let popup = render_bottom_popup(&app.chat_widget, width);
        assert!(
            popup.contains("The first team becomes the global default for Delegation."),
            "{popup}"
        );
        assert!(
            popup.contains("New Team") && popup.contains("Back"),
            "{popup}"
        );
    }
}

#[tokio::test]
async fn ag_agent_teams_render_the_full_roster_on_separate_lines() {
    let mut app = Box::pin(make_test_app()).await;
    let team = draft("first", "First Team", "openai").team;
    let config = Delegation {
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
    let menu = ui::list(&config, None, TeamList::Settings, &labels, 0);
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    let popup = render_bottom_popup(&app.chat_widget, 100);
    let members = popup
        .lines()
        .filter(|line| line.contains("Coordinator") || line.contains("Speed"))
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 3, "{popup}");
    assert!(
        members[0].contains("OpenAI / coordinator (High)")
            && members[0].contains("Assigns tasks and reviews"),
        "{popup}"
    );
    assert!(
        members[1].contains("Other Provider / Worker Model (Low)"),
        "{popup}"
    );
    assert!(
        members[2].contains("Other Provider / Worker Model (Medium)"),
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
    let access = CoordinationLevel::Review.suggested();
    app.save_delegation_access(&mut server, access).await?;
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

fn menu_action(menu: &codex_settings::Menu, index: usize) -> Action {
    let codex_settings::Event::Delegation(action) = &menu.items[index].event else {
        panic!("expected a team action")
    };
    action.as_ref().clone()
}
