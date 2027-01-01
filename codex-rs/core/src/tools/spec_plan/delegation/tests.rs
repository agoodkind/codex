use super::*;
use crate::session::tests::make_session_and_context;
use crate::session::tests::mcp_config_for_test;
use crate::session::tests::update_turn_settings_for_test;
use pretty_assertions::assert_eq;

#[tokio::test]
async fn ag_delegation_limits_the_registry_even_with_code_mode() -> anyhow::Result<()> {
    let (session, mut turn) = make_session_and_context().await;
    turn.code_mode_available = true;
    turn.multi_agent_version = MultiAgentVersion::V2;
    let config = Arc::make_mut(&mut turn.config);
    config.update_plan_enabled = true;
    config.experimental_request_user_input_enabled = true;
    config.web_search_mode.set(WebSearchMode::Live)?;
    config.multi_agent_v2.disable_native_tools = false;
    update_turn_settings_for_test(&mut turn, |settings| {
        let model = Arc::make_mut(&mut settings.model_info);
        model.tool_mode = Some(ToolMode::CodeModeOnly);
        model.use_responses_lite = false;
    });
    let mcp = Arc::new(codex_mcp::McpBinding::empty(mcp_config_for_test(
        &turn.config,
    )));
    let dynamic =
        DynamicToolSpec::Function(codex_protocol::dynamic_tools::DynamicToolFunctionSpec {
            name: "write_report".into(),
            description: "Write a report.".into(),
            input_schema: serde_json::json!({"type":"object","properties":{}}),
            output_schema: None,
            defer_loading: true,
        });
    for bits in 0..8 {
        let access = codex_protocol::delegation::Coordination {
            level: codex_protocol::delegation::CoordinationLevel::Share,
            inspect: bits & 1 != 0,
            web: bits & 2 != 0,
            commands: bits & 4 != 0,
        };
        let mode = access.mode();
        let store = ExtensionData::new("step");
        store.insert(mode);
        let router = build_tool_router(
            &session,
            &turn,
            turn.model_info(),
            &turn.initial_environments,
            &mcp,
            false,
            &store,
            None,
            std::slice::from_ref(&dynamic),
        )?;
        assert!(router.can_manage_children());
        assert!(router.exec_definitions().is_none());
        assert!(router.deferred_tools().next().is_none());
        let names = router.registered_tool_names_for_test();
        for name in &names {
            assert!(
                matches!(
                    name.name.as_str(),
                    "spawn_agent"
                        | "wait_agent"
                        | "list_agents"
                        | "send_message"
                        | "followup_task"
                        | "interrupt_agent"
                        | "list_agent_models"
                        | "request_user_input"
                        | "update_plan"
                        | "read_file"
                        | "search_files"
                        | "list_directory"
                ) || access.commands
                    && matches!(
                        name.name.as_str(),
                        "exec_command" | "write_stdin" | "apply_patch"
                    ),
                "{name}"
            );
        }
        assert_eq!(
            router.exposes_tool(&ToolName::plain("exec_command")),
            access.commands
        );
        assert_eq!(
            router.exposes_tool(&ToolName::plain("apply_patch")),
            access.commands && turn.model_info().apply_patch_tool_type.is_some()
        );
        for name in ["spawn_agent", "update_plan", "request_user_input"] {
            assert!(names.iter().any(|tool| tool.name == name), "{name}");
        }
        for name in ["read_file", "search_files", "list_directory"] {
            assert_eq!(
                router.exposes_tool(&ToolName::plain(name)),
                mode.coordination().unwrap().inspect
            );
        }
        assert_eq!(
            router
                .model_visible_specs()
                .iter()
                .any(|spec| matches!(spec, ToolSpec::WebSearch { .. })),
            mode.coordination().unwrap().web
        );
    }
    turn.multi_agent_version = MultiAgentVersion::Disabled;
    let store = ExtensionData::new("step");
    store.insert(ModeKind::Delegation);
    let result = build_tool_router(
        &session,
        &turn,
        turn.model_info(),
        &turn.initial_environments,
        &mcp,
        false,
        &store,
        None,
        &[],
    );
    assert!(result.err().is_some_and(|err| {
        err.to_string()
            .contains("Delegation requires subagent tools")
    }));
    turn.session_source =
        SessionSource::SubAgent(codex_protocol::protocol::SubAgentSource::ThreadSpawn {
            parent_thread_id: codex_protocol::ThreadId::new(),
            depth: 1,
            agent_path: Some(
                codex_protocol::AgentPath::try_from("/root/worker").expect("worker path"),
            ),
            agent_nickname: None,
            agent_role: None,
        });
    let worker = build_tool_router(
        &session,
        &turn,
        turn.model_info(),
        &turn.initial_environments,
        &mcp,
        false,
        &store,
        None,
        &[dynamic],
    )?;
    assert!(
        worker
            .registered_tool_names_for_test()
            .iter()
            .any(|name| name.name == "write_report")
    );
    Ok(())
}

#[tokio::test]
async fn ag_delegation_exposes_text_search_without_the_reserved_web_namespace() -> anyhow::Result<()>
{
    let (mut session, mut turn) = make_session_and_context().await;
    let mut extensions = codex_extension_api::ExtensionRegistryBuilder::new();
    extensions.tool_contributor(Arc::new(super::super::tests::NativeSearchPlanContributor));
    session.services.extensions = Arc::new(extensions.build());
    turn.multi_agent_version = MultiAgentVersion::V2;
    let config = Arc::make_mut(&mut turn.config);
    config.web_search_mode.set(WebSearchMode::Live)?;
    config.multi_agent_v2.disable_native_tools = false;
    update_turn_settings_for_test(&mut turn, |settings| {
        Arc::make_mut(&mut settings.model_info).use_responses_lite = true;
    });
    let step = crate::session::step_context::StepContext::for_test(Arc::new(turn));
    for mode in ModeKind::DELEGATION_MODES {
        let store = ExtensionData::new("step");
        store.insert(mode);
        let router = build_tool_router(
            &session,
            &step.turn,
            &step.settings.model_info,
            &step.environments,
            &step.mcp,
            false,
            &store,
            None,
            &[],
        )?;
        assert_eq!(
            router.exposes_tool(&ToolName::plain("search_web")),
            mode.coordination().unwrap().web
        );
        assert!(!router.exposes_tool(&ToolName::namespaced("web", "run")));
    }
    Ok(())
}
