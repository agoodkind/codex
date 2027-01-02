//! [ag] Exercise team selection through model requests and child creation.

use super::*;
use codex_config::config_toml::delegation::Capability;
use codex_config::config_toml::delegation::Delegation;
use codex_config::config_toml::delegation::Member;
use codex_config::config_toml::delegation::Team;
use codex_config::config_toml::delegation::TeamTarget;
use codex_protocol::config_types::CollaborationMode;
use codex_protocol::config_types::ModeKind;
use codex_protocol::config_types::Settings;
use pretty_assertions::assert_eq;
use std::collections::BTreeMap;

fn target(provider: &str, model: &str, reasoning_effort: Option<ReasoningEffort>) -> TeamTarget {
    TeamTarget {
        provider: provider.to_owned(),
        model: model.to_owned(),
        reasoning_effort,
    }
}

fn member(id: &str, capability: Capability, target: TeamTarget) -> Member {
    Member {
        id: id.to_owned(),
        capability,
        target,
    }
}

fn team(id: &str, subagents: Vec<Member>) -> Team {
    Team {
        id: id.to_owned(),
        name: id.to_owned(),
        coordinator: target("openai", INHERITED_MODEL, None),
        subagents,
    }
}

fn delegation_config(teams: Vec<Team>) -> Result<String> {
    Ok(toml::to_string(&BTreeMap::from([(
        "delegation",
        Delegation {
            teams,
            ..Default::default()
        },
    )]))?)
}

fn team_settings(team: &Team) -> ThreadSettingsOverrides {
    ThreadSettingsOverrides {
        collaboration_mode: Some(CollaborationMode {
            mode: ModeKind::Delegation.with_pair(Some(team.key())),
            settings: Settings {
                model: team.coordinator.model.clone(),
                reasoning_effort: team.coordinator.reasoning_effort.clone(),
                developer_instructions: None,
            },
        }),
        ..Default::default()
    }
}

fn done(id: &str) -> String {
    sse(vec![
        ev_response_created(id),
        ev_assistant_message(id, "Done."),
        ev_completed(id),
    ])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ag_team_members_configure_children_and_nested_spawns() -> Result<()> {
    skip_if_no_network!(Ok(()));
    let parent = start_mock_server().await;
    let remote = start_mock_server().await;
    let team = team(
        "review",
        vec![
            member(
                "lookup",
                Capability::Speed,
                target("openai", INHERITED_MODEL, Some(ReasoningEffort::Low)),
            ),
            member(
                "review",
                Capability::Deep,
                target("openai", REQUESTED_MODEL, Some(ReasoningEffort::High)),
            ),
            member(
                "remote",
                Capability::Balanced,
                target("other", INHERITED_MODEL, None),
            ),
            member(
                "retired",
                Capability::Speed,
                target("retired", INHERITED_MODEL, None),
            ),
        ],
    );
    let settings = format!(
        "{}\n[model_providers.other]\nname = 'Other'\nenv_key = 'CARGO_PKG_NAME'\nbase_url = '{}/v1'\ndiscover_models = false\nmodels = [{{id = '{INHERITED_MODEL}'}}]\n\n[agents.reader]\ndescription = 'Read a file.'\nconfig_file = 'reader.toml'\n",
        delegation_config(vec![team.clone()])?,
        remote.uri(),
    );
    let test = test_codex()
        .with_model_info_override(REQUESTED_MODEL, |model| {
            model.multi_agent_version = Some(codex_protocol::protocol::MultiAgentVersion::V2);
            model.supported_reasoning_levels = vec![ReasoningEffortPreset {
                effort: ReasoningEffort::High,
                description: "High effort.".to_owned(),
            }];
        })
        .with_model_info_override(INHERITED_MODEL, |model| {
            model.multi_agent_version = Some(codex_protocol::protocol::MultiAgentVersion::V2);
        })
        .with_pre_build_hook(move |home| {
            fs::write(home.join("config.toml"), &settings).expect("write team config");
            fs::write(
                home.join("reader.toml"),
                format!("model = '{INHERITED_MODEL}'\nmodel_reasoning_effort = 'low'\n"),
            )
            .expect("write role");
        })
        .with_config(enable_v2_spawn)
        .build_with_auto_env(&parent)
        .await?;
    test.codex
        .update_thread_settings(team_settings(&team))
        .await?;

    const ROOT_CALL: &str = "team-root-spawn";
    const CHILD_CALL: &str = "team-child-spawn";
    const CHILD_TASK: &str = "Review the team configuration.";
    const REMOTE_TASK: &str = "Check the public configuration docs.";
    let parent_spawn = mount_sse_once_match(
        &parent,
        |req: &wiremock::Request| {
            body_contains(req, TURN_1_PROMPT) && !body_contains(req, ROOT_CALL)
        },
        sse(vec![
            ev_response_created("team-root"),
            ev_function_call_with_namespace("team-missing", MULTI_AGENT_V2_NAMESPACE, "spawn_agent", &json!({"task_name":"missing", "message":"Find the settings."}).to_string()),
            ev_function_call_with_namespace("team-override", MULTI_AGENT_V2_NAMESPACE, "spawn_agent", &json!({"task_name":"override", "message":"Find the settings.", "team_member":"review", "reasoning_effort":"low"}).to_string()),
            ev_function_call_with_namespace("team-ineligible", MULTI_AGENT_V2_NAMESPACE, "spawn_agent", &json!({"task_name":"ineligible", "message":"Find the settings.", "team_member":"remote"}).to_string()),
            ev_function_call_with_namespace("team-wrong-effort", MULTI_AGENT_V2_NAMESPACE, "spawn_agent", &json!({"task_name":"wrong", "message":"Find the settings.", "model":REQUESTED_MODEL, "reasoning_effort":"low"}).to_string()),
            ev_function_call_with_namespace(ROOT_CALL, MULTI_AGENT_V2_NAMESPACE, "spawn_agent", &json!({"task_name":"review", "message":CHILD_TASK, "agent_type":"reader", "model":REQUESTED_MODEL, "reasoning_effort":"high", "fork_turns":"none"}).to_string()),
            ev_completed("team-root"),
        ]),
    ).await;
    let child_spawn = mount_sse_once_match(
        &parent,
        |req: &wiremock::Request| {
            body_contains(req, r#"\"agent_name\":\"/root/review\""#)
                && !body_contains(req, CHILD_CALL)
        },
        sse(vec![
            ev_response_created("team-child"),
            ev_function_call_with_namespace(
                CHILD_CALL,
                "provider_agents",
                "spawn_agent",
                &json!({"task_name":"remote", "task":REMOTE_TASK, "fork_turns":"none"}).to_string(),
            ),
            ev_completed("team-child"),
        ]),
    )
    .await;
    let parent_done = mount_sse_once_match(
        &parent,
        |req: &wiremock::Request| body_contains(req, ROOT_CALL),
        done("team-root-done"),
    )
    .await;
    let mut report = ev_function_call_with_namespace(
        "private-report",
        MULTI_AGENT_V2_NAMESPACE,
        "send_message",
        &json!({"target":"remote","message":"private payload"}).to_string(),
    );
    report["item"]["encrypted_function_args"] = json!(["message"]);
    mount_sse_once_match(
        &parent,
        |req: &wiremock::Request| {
            body_contains(req, CHILD_CALL) && !body_contains(req, "private-report")
        },
        sse(vec![
            ev_response_created("report"),
            report,
            ev_completed("report"),
        ]),
    )
    .await;
    let report_result = mount_sse_once_match(
        &parent,
        |req: &wiremock::Request| body_contains(req, "private-report"),
        done("team-child-done"),
    )
    .await;
    let remote_done = mount_sse_sequence(&remote, vec![done("team-remote")]).await;

    let mut created = test.thread_manager.subscribe_thread_created();
    test.submit_text_turn(TURN_1_PROMPT).await?;
    let child_id = created.try_recv()?;
    let child = test.thread_manager.get_thread(child_id).await?;
    wait_for_event(&child, |event| matches!(event, EventMsg::TurnComplete(_))).await;
    let remote_id = created.try_recv()?;
    let remote_thread = test.thread_manager.get_thread(remote_id).await?;
    wait_for_event(&remote_thread, |event| {
        matches!(event, EventMsg::TurnComplete(_))
    })
    .await;
    assert!(created.try_recv().is_err());

    let request = parent_spawn.single_request().body_json();
    let native = namespace_child_tool(&request, MULTI_AGENT_V2_NAMESPACE, "spawn_agent")
        .context("native spawn")?;
    let shared = namespace_child_tool(&request, "provider_agents", "spawn_agent")
        .context("provider spawn")?;
    assert!(
        native["parameters"]["properties"]
            .get("team_member")
            .is_none()
    );
    let description = native["description"]
        .as_str()
        .context("native description")?;
    assert!(
        description.contains("Complex reasoning") && description.contains("reasoning effort high")
    );
    assert!(!description.contains("retired"));
    assert_eq!(
        shared["parameters"]["properties"]["team_member"]["enum"],
        json!(["remote"])
    );
    for field in ["model", "model_provider", "reasoning_effort"] {
        assert!(
            shared["parameters"]["properties"].get(field).is_none(),
            "{shared}"
        );
    }
    let output = parent_done.single_request();
    for (id, error) in [
        ("team-missing", "Specify the team model"),
        ("team-wrong-effort", "configured reasoning effort"),
        ("team-override", "Use team_member"),
        ("team-ineligible", "unavailable for this spawn tool"),
    ] {
        assert!(output.function_call_output(id).to_string().contains(error));
    }
    let child_request = child_spawn.single_request().body_json();
    assert_eq!(child_request["model"], REQUESTED_MODEL);
    assert_eq!(child_request["reasoning"]["effort"], "high");
    assert_eq!(
        remote_thread.config_snapshot().await.model_provider_id,
        "other"
    );
    let report = report_result
        .single_request()
        .function_call_output("private-report");
    assert!(
        report.to_string().contains("cannot read a private message"),
        "{report}"
    );
    let remote_request = remote_done.single_request().body_json();
    assert_eq!(remote_request["model"], INHERITED_MODEL);
    let remote_input = remote_request["input"].to_string();
    assert!(remote_input.contains(REMOTE_TASK));
    assert!(!remote_input.contains(CHILD_TASK));
    assert!(!remote_input.contains(TURN_1_PROMPT));
    Ok(())
}

#[tokio::test]
async fn ag_team_config_reload_preserves_selection_until_a_team_switch() -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = start_mock_server().await;
    let selected = team(
        "selected",
        vec![member(
            "current",
            Capability::Balanced,
            target("openai", INHERITED_MODEL, None),
        )],
    );
    let replacement = team(
        "replacement",
        vec![member(
            "new",
            Capability::Speed,
            target("openai", INHERITED_MODEL, None),
        )],
    );
    let config = delegation_config(vec![selected.clone()])?;
    let test = test_codex()
        .with_model_info_override(INHERITED_MODEL, |model| {
            model.multi_agent_version = Some(codex_protocol::protocol::MultiAgentVersion::V2);
        })
        .with_pre_build_hook(move |home| {
            fs::write(home.join("config.toml"), &config).expect("write original team");
        })
        .with_config(enable_v2_spawn)
        .build_with_auto_env(&server)
        .await?;
    test.codex
        .update_thread_settings(team_settings(&selected))
        .await?;
    let unavailable = test
        .codex
        .update_thread_settings(team_settings(&replacement))
        .await
        .unwrap_err();
    assert!(unavailable.to_string().contains("unavailable Agent Team"));

    let mut edited = selected.clone();
    edited.subagents[0].id = "revised".into();
    let current = test.codex.config().await;
    let mut next = current.as_ref().clone();
    next.config_layer_stack = next.config_layer_stack.with_user_config(
        &next.codex_home.join("config.toml"),
        toml::from_str(&delegation_config(vec![
            edited.clone(),
            replacement.clone(),
        ])?)?,
    )?;
    assert_eq!(
        test.codex.refresh_runtime_config(current, next).await,
        codex_core::ConfigRefreshOutcome::Published
    );

    let responses = mount_sse_sequence(
        &server,
        vec![
            done("current-roster"),
            done("edited-roster"),
            done("replacement-roster"),
        ],
    )
    .await;
    test.submit_text_turn("Keep the selected team.").await?;
    let mut selection = team_settings(&edited);
    selection.model = Some(edited.coordinator.model.clone());
    test.codex.update_thread_settings(selection).await?;
    test.submit_text_turn("Use the edited team.").await?;
    test.codex
        .update_thread_settings(team_settings(&replacement))
        .await?;
    test.submit_text_turn("Use the replacement team.").await?;
    let requests = responses.requests();
    for (request, member_id) in requests.iter().zip(["current", "revised", "new"]) {
        let body = request.body_json();
        let native = namespace_child_tool(&body, MULTI_AGENT_V2_NAMESPACE, "spawn_agent")
            .context("native spawn")?;
        assert!(
            native["description"]
                .as_str()
                .is_some_and(|text| text.contains(&format!("`{member_id}`")))
        );
    }
    assert_eq!(requests.len(), 3);
    Ok(())
}
