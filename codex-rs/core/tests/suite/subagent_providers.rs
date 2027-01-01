//! [ag] Check the destination of the actual child request, including duplicate model IDs.

use super::*;
use pretty_assertions::assert_eq;
use test_case::test_case;

#[test_case("retired", Some("any"), "unavailable"; "missing provider")]
#[test_case("other", None, "Specify both"; "provider without a model")]
#[test_case("other", Some("any"), "CODEX_MISSING_SUBAGENT_KEY"; "missing credential")]
#[tokio::test]
async fn ag_subagent_rejects_invalid_selection(
    provider: &str,
    model: Option<&str>,
    expected: &str,
) -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = start_mock_server().await;
    let test = test_codex()
        .with_pre_build_hook(|home| {
            std::fs::write(
                home.join("config.toml"),
                r#"
[model_providers.other]
name = "Other"
base_url = "http://127.0.0.1:1/v1"
env_key = "CODEX_MISSING_SUBAGENT_KEY"
discover_models = false
models = [{id = "any"}]
"#,
            )
            .expect("write provider")
        })
        .with_config(enable_v2_spawn)
        .build_with_auto_env(&server)
        .await?;
    let spawn = ev_function_call_with_namespace(
        SPAWN_CALL_ID, "provider_agents", "spawn_agent",
        &json!({"task":"Check settings", "task_name":"worker", "model_provider":provider, "model":model}).to_string(),
    );
    let calls = mount_sse_sequence(
        &server,
        vec![
            sse(vec![
                ev_response_created("spawn"),
                spawn,
                ev_completed("spawn"),
            ]),
            sse(vec![
                ev_response_created("done"),
                ev_assistant_message("result", "Done."),
                ev_completed("done"),
            ]),
        ],
    )
    .await;
    test.submit_text_turn(TURN_1_PROMPT).await?;
    let result = calls.requests()[1].function_call_output(SPAWN_CALL_ID);
    assert!(result["output"].to_string().contains(expected), "{result}");
    assert_eq!(
        test.thread_manager.list_thread_ids().await,
        vec![test.session_configured.thread_id]
    );
    Ok(())
}

#[test_case("prefer", None, INHERITED_MODEL; "preference only guides the parent")]
#[test_case("default", None, INHERITED_MODEL; "ignore retired default")]
#[test_case("default", Some(INHERITED_MODEL), INHERITED_MODEL; "explicit choice overrides the default")]
#[test_case("force", None, INHERITED_MODEL; "ignore retired force")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ag_subagent_legacy_rules(
    mode: &str,
    requested: Option<&str>,
    expected: &str,
) -> Result<()> {
    skip_if_no_network!(Ok(()));
    let server = start_mock_server().await;
    let settings = format!(
        r#"
[subagent_model]
mode = "{mode}"
provider = "openai"
model = "{REQUESTED_MODEL}"

[agents.reader]
description = "Review a file."
config_file = "reader.toml"
"#
    );
    let mut args = json!({"message": CHILD_PROMPT});
    if let Some(model) = requested {
        args["model"] = json!(model);
    }
    if mode == "force" {
        args["agent_type"] = json!("reader");
    }
    let snapshot = spawn_child_and_capture_snapshot(&server, args, |builder| {
        builder.with_pre_build_hook(move |home| {
            std::fs::write(home.join("config.toml"), &settings).expect("write settings");
            std::fs::write(
                home.join("reader.toml"),
                format!("model = \"{INHERITED_MODEL}\"\ndeveloper_instructions = \"Read only.\""),
            )
            .expect("write role");
        })
    })
    .await?;
    assert_eq!(snapshot.model, expected);
    Ok(())
}

#[test_case("force", "all", true; "force preserves the account after a restart")]
#[test_case("force", "none", true; "temporary children retain the provider during an update")]
#[test_case("default", "none", false; "explicit target overrides retired default")]
#[test_case("prefer", "all", false; "prefer permits explicit account selection")]
#[tokio::test]
async fn ag_subagent_provider(mode: &str, history: &str, conflict: bool) -> Result<()> {
    skip_if_no_network!(Ok(()));
    let parent = start_mock_server().await;
    let child = start_mock_server().await;
    let settings = format!(
        r#"
[subagent_model]
mode = "{mode}"
provider = "other"
model = "{INHERITED_MODEL}"

[model_providers.other]
name = "Other"
env_key = "CARGO_PKG_NAME"
base_url = "{}/v1"
discover_models = false
models = [{{id = "{INHERITED_MODEL}"}}]
"#,
        child.uri()
    );
    let temporary = conflict && history == "none";
    const PARENT_INSTRUCTIONS: &str = "Follow the original model's writing style.";
    const SHARED_INSTRUCTIONS: &str = "Review the workspace rules before editing.";
    let test = test_codex()
        .with_model_info_override(INHERITED_MODEL, |model| {
            model
                .model_messages
                .as_mut()
                .expect("parent instruction metadata")
                .instructions_template = Some(PARENT_INSTRUCTIONS.into());
        })
        .with_pre_build_hook(move |home| {
            std::fs::write(home.join("config.toml"), &settings).expect("write settings")
        })
        .with_config(move |config| {
            enable_v2_spawn(config);
            if conflict {
                config.subagent_model = Some(codex_config::config_toml::SubagentModel {
                    provider: "other".into(),
                    model: INHERITED_MODEL.into(),
                    mode: codex_config::config_toml::SubagentModelMode::Force,
                });
            }
            config.ephemeral = temporary;
            config.developer_instructions = Some(SHARED_INSTRUCTIONS.into());
            config.multi_agent_v2.expose_spawn_agent_model_overrides = true;
        })
        .build_with_auto_env(&parent)
        .await?;
    let mut args = json!({"task": CHILD_PROMPT, "task_name": "worker", "fork_turns": history});
    if conflict {
        args["model_provider"] = json!("openai");
        args["model"] = json!("unavailable");
    } else {
        args["model_provider"] = json!("other");
        args["model"] = json!(INHERITED_MODEL);
    }
    let spawn = ev_function_call_with_namespace(
        SPAWN_CALL_ID,
        "provider_agents",
        "spawn_agent",
        &args.to_string(),
    );
    let finish = |id| {
        sse(vec![
            ev_response_created(id),
            ev_assistant_message(id, "Done."),
            ev_completed(id),
        ])
    };
    let parents = mount_sse_sequence(
        &parent,
        vec![
            sse(vec![
                ev_response_created("spawn"),
                spawn,
                ev_completed("spawn"),
            ]),
            finish("parent"),
        ],
    )
    .await;
    let children = mount_sse_sequence(&child, vec![finish("child")]).await;
    let mut created = test.thread_manager.subscribe_thread_created();
    test.submit_text_turn(TURN_1_PROMPT).await?;
    let parent_requests = parents.requests();
    assert_eq!(parent_requests.len(), 2);
    let request = parent_requests[0].body_json();
    assert!(request["input"].to_string().contains(PARENT_INSTRUCTIONS));
    let tools = request["tools"].as_array().expect("parent tools");
    let spawn = tools
        .iter()
        .find(|tool| tool["name"] == "provider_agents")
        .expect("provider tools")["tools"]
        .as_array()
        .expect("provider functions")
        .iter()
        .find(|tool| tool["name"] == "spawn_agent")
        .expect("spawn tool");
    let fields = &spawn["parameters"]["properties"];
    assert_eq!(fields.get("model").is_some(), !conflict);
    assert_eq!(fields.get("model_provider").is_some(), !conflict);
    if conflict {
        assert!(!tools.iter().any(|tool| {
            tool["name"] == MULTI_AGENT_V2_NAMESPACE
                && tool["tools"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(|item| item["name"] == "spawn_agent"))
        }));
    }
    assert_eq!(
        test.codex.config_snapshot().await.model_provider_id,
        "openai"
    );
    let child_id = created.try_recv()?;
    let child_thread = test.thread_manager.get_thread(child_id).await?;
    wait_for_event(&child_thread, |event| {
        matches!(event, EventMsg::TurnComplete(_))
    })
    .await;
    assert_eq!(
        child_thread.config_snapshot().await.model_provider_id,
        "other"
    );
    let body = children.single_request().body_json();
    assert_eq!(body["model"], INHERITED_MODEL);
    let child_input = body["input"].to_string();
    assert!(!child_input.contains(PARENT_INSTRUCTIONS));
    assert!(child_input.contains(SHARED_INSTRUCTIONS));
    assert_eq!(child_input.contains(TURN_1_PROMPT), history == "all");
    assert!(child_input.contains(CHILD_PROMPT));
    if temporary {
        let target = test_codex()
            .with_config(|config| config.ephemeral = true)
            .build_with_auto_env(&parent)
            .await?;
        let mut options = test.start_thread_options().await;
        options.initial_history =
            codex_history::InitialHistory::Resumed(codex_history::ResumedHistory {
                history_revision: None,
                conversation_id: test.session_configured.thread_id,
                rollout_path: None,
                history: Arc::new(
                    test.codex
                        .ephemeral_history_for_update()
                        .await
                        .context("temporary history")?,
                ),
            });
        let root = target.thread_manager.start_thread(options).await?.thread;
        let child_history = child_thread
            .ephemeral_history_for_update()
            .await
            .context("temporary history")?;
        let restored = target
            .thread_manager
            .load_temporary_update_agent(
                &root,
                child_id,
                Arc::new(child_history),
                test.config.developer_instructions.clone(),
            )
            .await?
            .thread;
        assert_eq!(restored.config_snapshot().await.model_provider_id, "other");
        assert_eq!(restored.agent_tree_id(), root.agent_tree_id());
        assert!(restored.rollout_path().is_none());
    } else if conflict {
        child_thread.shutdown_and_wait().await?;
        drop(child_thread);
        let resumed = test_codex()
            .with_config(enable_v2_spawn)
            .restart_with_auto_env(&parent, &test)
            .await?;
        drop(test);
        let followup = ev_function_call_with_namespace(
            "queue",
            "provider_agents",
            "followup_task",
            &json!({"target":"worker","task":"Check the first result."}).to_string(),
        );
        let replies = mount_sse_sequence(&child, vec![finish("checked")]).await;
        let followups = mount_sse_sequence(
            &parent,
            vec![
                sse(vec![
                    ev_response_created("resume"),
                    followup,
                    ev_completed("resume"),
                ]),
                finish("resumed"),
            ],
        )
        .await;
        resumed.submit_text_turn("Check the result.").await?;
        let restored = resumed
            .thread_manager
            .get_thread(child_id)
            .await
            .with_context(|| {
                followups.requests()[1]
                    .function_call_output("queue")
                    .to_string()
            })?;
        assert_eq!(restored.config_snapshot().await.model_provider_id, "other");
        assert_eq!(restored.config_snapshot().await.model, INHERITED_MODEL);
        wait_for_event(&restored, |event| {
            matches!(event, EventMsg::TurnComplete(_))
        })
        .await;
        let request = replies.single_request().body_json();
        assert!(
            request["input"]
                .to_string()
                .contains("Check the first result.")
        );
    }
    Ok(())
}
