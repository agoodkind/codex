use super::*;
use crate::app::test_support::make_test_app;
use crate::chatwidget::tests::helpers::make_chatwidget_manual_with_sender;
use crate::chatwidget::tests::helpers::render_bottom_popup;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Member;
use crossterm::event::KeyCode;
use pretty_assertions::assert_eq;
use tokio::sync::mpsc::UnboundedReceiver;

fn team(id: &str, name: &str) -> Team {
    Team {
        id: id.into(),
        name: name.into(),
        coordinator: TeamTarget {
            provider: "openai".into(),
            model: "coordinator-model".into(),
            reasoning_effort: None,
        },
        subagents: vec![Member {
            id: "worker".into(),
            capability: Capability::Balanced,
            target: TeamTarget {
                provider: "openai".into(),
                model: "worker-model".into(),
                reasoning_effort: None,
            },
        }],
    }
}

fn take_setup_action(events: &mut UnboundedReceiver<AppEvent>) -> Action {
    while let Ok(event) = events.try_recv() {
        if let AppEvent::ForkSetting(Event::Delegation(action)) = event {
            return *action;
        }
    }
    panic!("expected a team setup action");
}

#[tokio::test]
async fn ag_team_setup_access_returns_to_levels_and_can_keep_global_setting() {
    let (mut chat, _tx, mut events, _op_rx) = make_chatwidget_manual_with_sender().await;
    let team = team("first", "Everyday");
    let recommended = CoordinationLevel::Review;
    chat.local_settings.delegation.access = CoordinationLevel::Share.suggested();
    chat.open_setup_coordination(team.clone(), recommended);

    let popup = render_bottom_popup(&chat, 106);
    assert!(
        popup.contains("Codex recommends Verify and Review Only for Everyday."),
        "{popup}"
    );
    assert!(
        popup
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("The current global setting is Share the Work Equally."),
        "{popup}"
    );
    assert!(popup.contains("Keep Current Setting"), "{popup}");

    chat.handle_key_event(KeyCode::Enter.into());
    let Action::SetupAccess(selected, recommendation, access) = take_setup_action(&mut events)
    else {
        panic!("expected the recommended access picker");
    };
    assert_eq!(selected, team);
    assert_eq!(recommendation, recommended);
    assert_eq!(access, recommended.suggested());

    chat.open_setup_access_checkboxes(selected, recommendation, access);
    chat.handle_key_event(KeyCode::Esc.into());
    assert!(matches!(take_setup_action(&mut events), Action::ToolsBack));
    chat.open_setup_coordination(team.clone(), recommended);
    for _ in 0..3 {
        chat.handle_key_event(KeyCode::Down.into());
    }
    chat.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(
        take_setup_action(&mut events),
        Action::SetupDone(saved) if saved == team
    ));
}

#[test]
fn ag_team_setup_confirmation_identifies_an_unnamed_team_by_its_models() {
    let team = team("first", "");
    let config = Delegation {
        default_team: Some(team.id.clone()),
        teams: vec![team.clone()],
        ..Default::default()
    };
    let mut labels = ui::TeamLabels::default();
    labels.models.insert(
        "openai".into(),
        [
            ("coordinator-model".into(), "Neon".into()),
            ("worker-model".into(), "Helium".into()),
        ]
        .into_iter()
        .collect(),
    );

    let view = setup_done_menu(&config, team, 0, &labels, ModeKind::Delegation, true);
    assert_eq!(view.title, "Saved Neon / Helium");
}

#[tokio::test]
async fn ag_team_setup_saves_access_without_enabling_the_team_in_the_current_chat() -> Result<()> {
    crate::boxed_future!(check_setup_defaults()).await
}

async fn check_setup_defaults() -> Result<()> {
    let mut app = crate::boxed_future!(make_test_app()).await;
    let mut server =
        crate::boxed_future!(crate::start_embedded_app_server_for_picker(&app.config)).await?;
    app.bind_test_backend(server.backend_id());
    let old_mode = app.chat_widget.active_mode_kind();
    let first = team("first", "Everyday");
    let mut config = Delegation {
        teams: vec![first.clone()],
        default_team: Some(first.id.clone()),
        ..Default::default()
    };
    app.save_team_preferences(&mut server, config.clone())
        .await?;
    app.after_setup_action(&mut server, Action::SetupDone(first.clone()))
        .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Saved Everyday"), "{popup}");
    assert!(
        popup.contains("global default when entering Delegation"),
        "{popup}"
    );
    assert!(
        popup.contains("coordinator-model") && popup.contains("worker-model"),
        "{popup}"
    );
    assert!(
        popup.contains("Provider Overrides") && popup.contains("Use Team Now"),
        "{popup}"
    );
    assert!(
        popup
            .lines()
            .any(|line| line.contains("›") && line.contains("Done")),
        "{popup}"
    );
    assert!(!popup.contains("Global Default"), "{popup}");
    assert_eq!(
        app.load_local_settings().await?.0.delegation.access,
        config.access
    );
    assert_eq!(app.chat_widget.active_mode_kind(), old_mode);

    let second = team("second", "Deep Review");
    config.teams.push(second.clone());
    app.save_team_preferences(&mut server, config.clone())
        .await?;
    let recommended = CoordinationLevel::Review;
    let access = recommended.suggested();
    app.after_setup_action(
        &mut server,
        Action::SetupAccess(second.clone(), recommended, access),
    )
    .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(popup.contains("Allowed Tools"), "{popup}");
    assert_eq!(app.load_local_settings().await?.0.delegation.access, access);
    app.after_setup_action(&mut server, Action::SetupDone(second.clone()))
        .await?;
    let popup = render_bottom_popup(&app.chat_widget, 106);
    assert!(
        popup.contains("Saved Deep Review") && popup.contains("Global Default"),
        "{popup}"
    );
    assert!(
        !popup.contains("global default when entering Delegation"),
        "{popup}"
    );
    let resolved = app.load_local_settings().await?.0.delegation;
    assert_eq!(resolved.default_team, Some(first.id));
    assert_eq!(resolved.access, access);
    assert_eq!(app.chat_widget.active_mode_kind(), old_mode);

    let external = CoordinationLevel::Share.suggested();
    config_update::write_config_batch(
        server.request_handle(),
        vec![config_update::replace_config_value(
            "delegation.access",
            serde_json::to_value(external)?,
        )],
    )
    .await?;
    let error = app
        .after_setup_action(
            &mut server,
            Action::SetupAccess(second, recommended, access),
        )
        .await
        .expect_err("a stale setup cannot overwrite newer preferences");
    assert!(
        error
            .to_string()
            .contains("settings changed in another client")
    );
    assert_eq!(
        app.load_local_settings().await?.0.delegation.access,
        external
    );
    Ok(())
}
