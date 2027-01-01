use super::*;
use crate::app::test_support::make_test_app;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use codex_protocol::delegation::CoordinationLevel;
use codex_settings::subagent::stage_delete;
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
async fn ag_plan_delegation_waits_for_an_explicit_level() {
    let mut app = Box::pin(make_test_app()).await;
    let team = draft("first", "Everyday", "openai").team;
    let menu = ui::plan(ThreadId::new(), Some(team), None, 0);
    app.chat_widget
        .show_selection_view(fork::delegation_view(menu));
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Choose a Level"), "{popup}");
    assert!(popup.contains("review its tools"), "{popup}");
    assert!(popup.contains("Confirm a coordination level."), "{popup}");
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
async fn ag_empty_team_menu_separates_capabilities_at_tablet_width() {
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
        for capability in Capability::ALL {
            assert!(
                popup
                    .lines()
                    .any(|line| line.trim_start().starts_with(capability.label())),
                "{popup}"
            );
        }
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
        .filter(|line| line.contains("Coordinator:") || line.contains("Speed:"))
        .collect::<Vec<_>>();
    assert_eq!(members.len(), 3, "{popup}");
    assert!(
        members[0].contains("Coordinator: OpenAI / coordinator (High)"),
        "{popup}"
    );
    assert!(
        members[1].contains("Speed: Other Provider / Worker Model (Low)"),
        "{popup}"
    );
    assert!(
        members[2].contains("Speed: Other Provider / Worker Model (Medium)"),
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

    assert!(stage_delete(&mut config, "first", None).is_err());
    stage_delete(&mut config, "first", Some("second".into()))?;
    app.save_team_preferences(&mut server, config.clone())
        .await?;
    let (reopened, _) = app.load_local_settings().await?;
    assert_eq!(reopened.delegation, config);
    assert_eq!(config.teams, [second.team]);
    assert_eq!(config.default_team.as_deref(), Some("second"));
    assert_eq!(
        config.provider_overrides,
        BTreeMap::from([("openai".into(), "second".into())])
    );
    Ok(())
}
